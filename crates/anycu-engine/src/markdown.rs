//! A small Markdown → HTML converter for `paste` with `format: "markdown"`, and the plain
//! text of either (the clipboard's fallback, and what a field shows once pasted).
//!
//! Covers what agents write: headings, paragraphs, bold, italic, inline code, links, bullet
//! and numbered lists (one level of nesting by indentation), block quotes, code blocks and
//! horizontal rules. Everything else is kept as text, HTML-escaped.

/// HTML for `md`.
pub fn to_html(md: &str) -> String {
    let mut out = String::new();
    let mut para: Vec<String> = Vec::new();
    // Open lists: (ordered, indent).
    let mut lists: Vec<(bool, usize)> = Vec::new();
    let mut in_code = false;
    let flush_para = |out: &mut String, para: &mut Vec<String>| {
        if !para.is_empty() {
            out.push_str("<p>");
            out.push_str(
                &para
                    .iter()
                    .map(|l| inline(l))
                    .collect::<Vec<_>>()
                    .join("<br>"),
            );
            out.push_str("</p>");
            para.clear();
        }
    };
    let close_lists = |out: &mut String, lists: &mut Vec<(bool, usize)>, keep: usize| {
        while lists.len() > keep {
            let (ordered, _) = lists.pop().expect("list");
            out.push_str(if ordered { "</li></ol>" } else { "</li></ul>" });
        }
    };
    for raw in md.lines() {
        if raw.trim_start().starts_with("```") {
            flush_para(&mut out, &mut para);
            close_lists(&mut out, &mut lists, 0);
            out.push_str(if in_code {
                "</code></pre>"
            } else {
                "<pre><code>"
            });
            in_code = !in_code;
            continue;
        }
        if in_code {
            out.push_str(&escape(raw));
            out.push('\n');
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        let line = raw.trim();
        if line.is_empty() {
            flush_para(&mut out, &mut para);
            close_lists(&mut out, &mut lists, 0);
            continue;
        }
        if let Some((level, text)) = heading(line) {
            flush_para(&mut out, &mut para);
            close_lists(&mut out, &mut lists, 0);
            out.push_str(&format!("<h{level}>{}</h{level}>", inline(text)));
            continue;
        }
        if matches!(line, "---" | "***" | "___") {
            flush_para(&mut out, &mut para);
            close_lists(&mut out, &mut lists, 0);
            out.push_str("<hr>");
            continue;
        }
        if let Some((ordered, text)) = list_item(line) {
            flush_para(&mut out, &mut para);
            match lists.last() {
                Some(&(o, i)) if i == indent && o == ordered => out.push_str("</li><li>"),
                Some(&(_, i)) if indent > i => {
                    lists.push((ordered, indent));
                    out.push_str(if ordered { "<ol><li>" } else { "<ul><li>" });
                }
                _ => {
                    let keep = lists.iter().take_while(|(_, i)| *i <= indent).count();
                    close_lists(&mut out, &mut lists, keep);
                    match lists.last() {
                        Some(&(o, i)) if i == indent && o == ordered => out.push_str("</li><li>"),
                        _ => {
                            lists.push((ordered, indent));
                            out.push_str(if ordered { "<ol><li>" } else { "<ul><li>" });
                        }
                    }
                }
            }
            out.push_str(&inline(text));
            continue;
        }
        if let Some(q) = line.strip_prefix('>') {
            flush_para(&mut out, &mut para);
            close_lists(&mut out, &mut lists, 0);
            out.push_str(&format!(
                "<blockquote>{}</blockquote>",
                inline(q.trim_start())
            ));
            continue;
        }
        if !lists.is_empty() && indent > 0 {
            // A continuation line of a list item.
            out.push_str("<br>");
            out.push_str(&inline(line));
            continue;
        }
        close_lists(&mut out, &mut lists, 0);
        para.push(line.to_string());
    }
    if in_code {
        out.push_str("</code></pre>");
    }
    flush_para(&mut out, &mut para);
    close_lists(&mut out, &mut lists, 0);
    out
}

/// What the formatted text reads as plain text (bullets as "• ", numbers kept).
pub fn to_plain(md: &str) -> String {
    let mut out = Vec::new();
    for raw in md.lines() {
        let line = raw.trim_end();
        let t = line.trim_start();
        if t.starts_with("```") {
            continue;
        }
        let indent = &line[..line.len() - t.len()];
        let text = if let Some((_, h)) = heading(t) {
            h.to_string()
        } else if let Some((ordered, item)) = list_item(t) {
            if ordered {
                t.to_string()
            } else {
                format!("{indent}• {item}")
            }
        } else if let Some(q) = t.strip_prefix('>') {
            q.trim_start().to_string()
        } else {
            line.to_string()
        };
        out.push(strip_inline(&text));
    }
    out.join("\n")
}

/// The plain text of an HTML fragment (tags dropped, block ends as new lines).
pub fn html_to_plain(html: &str) -> String {
    let mut out = String::new();
    let mut tag = String::new();
    let mut in_tag = false;
    // Line breaks the last tags added (a closing </p> at the very end adds none to the text).
    let mut tag_breaks = 0;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let closing = tag.starts_with('/');
                let name = tag_name(&tag);
                let block = matches!(
                    name.as_str(),
                    "p" | "div"
                        | "li"
                        | "ul"
                        | "ol"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "tr"
                        | "blockquote"
                        | "pre"
                        | "hr"
                );
                if name == "br" || (block && !out.is_empty() && !out.ends_with('\n')) {
                    out.push('\n');
                    tag_breaks += 1;
                }
                if name == "li" && !closing {
                    out.push_str("• ");
                    tag_breaks = 0;
                }
            }
            c if in_tag => tag.push(c),
            c => {
                out.push(c);
                tag_breaks = 0;
            }
        }
    }
    out.truncate(out.len() - tag_breaks);
    unescape(out.trim_end_matches([' ', '\t']))
}

/// The text a safety check should see for an HTML paste: `html_to_plain`, plus a line break
/// whenever the HTML holds something that may render one that the plain text doesn't show.
///
/// Fails closed: a paste target lays HTML out with its own rules, so anything this module
/// doesn't model counts as a line break: a tag other than the inline ones (`b`, `i`, `u`,
/// `em`, `strong`, `a`, `code`, `span`) and the blocks `html_to_plain` already breaks on
/// (`<section>`, tables, `<dl>`, comments…), a `style` attribute (`display:block`), an
/// unclosed `<`, or an entity `unescape` doesn't decode (`&NewLine;`, `&#10` without `;`,
/// `&#0000000010;`).
pub fn html_policy_text(html: &str) -> String {
    let plain = html_to_plain(html);
    if html_may_break(html) {
        format!("{plain}\n")
    } else {
        plain
    }
}

/// Tags `html_to_plain` models: inline ones (no break) and blocks (a break between blocks).
const INLINE_TAGS: &[&str] = &["b", "i", "u", "em", "strong", "a", "code", "span", "br"];
const BLOCK_TAGS: &[&str] = &[
    "p",
    "div",
    "li",
    "ul",
    "ol",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "tr",
    "blockquote",
    "pre",
    "hr",
];

/// Whitespace as the HTML tokenizer sees it inside a tag: ASCII space, tab, LF, FF and CR
/// only (a no-break or ideographic space is part of a tag name or value).
fn html_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r')
}

/// A tag's lower-cased name (`tag` is what sits between `<` and `>`).
fn tag_name(tag: &str) -> String {
    tag.trim_start_matches('/')
        .split(|c: char| html_space(c) || c == '/')
        .next()
        .unwrap_or("")
        .to_lowercase()
}

/// Whether `html` holds markup or an entity that may render a line break `html_to_plain`
/// doesn't show (see `html_policy_text`).
///
/// Any block tag (`hr` and `br` included, opening or closing) counts as a line break unless
/// the whole fragment is exactly one block element around all of its content
/// (`<p>…</p>`, nothing before or after, no other block inside). Text next to a block
/// (`hi<p></p>`, `hi<hr>`, `hi</p>`) is a break.
fn html_may_break(html: &str) -> bool {
    let mut rest = html;
    // Block tags seen: (start, end after `>`, closing, name).
    let mut blocks: Vec<(usize, usize, bool, String)> = Vec::new();
    while let Some(i) = rest.find(['<', '&']) {
        let tail = &rest[i + 1..];
        if rest[i..].starts_with('<') {
            // The tag ends at the first `>` outside quoted attribute values. Where that differs
            // from the first `>` (a `>` inside a quoted value), tokenizers can disagree: fail closed.
            let Some(end) = tag_end(tail) else {
                return true;
            };
            if tail.find('>') != Some(end) {
                return true;
            }
            let tag = &tail[..end];
            let name = tag_name(tag);
            let known = INLINE_TAGS.contains(&name.as_str()) || BLOCK_TAGS.contains(&name.as_str());
            if !known || name == "br" || name == "hr" || tag.to_lowercase().contains("style") {
                return true;
            }
            if BLOCK_TAGS.contains(&name.as_str()) {
                // A self-closing block (`<p/>`) wraps nothing: a break.
                if tag.ends_with('/') {
                    return true;
                }
                let start = html.len() - rest.len() + i;
                blocks.push((start, start + 1 + end + 1, tag.starts_with('/'), name));
            }
            rest = &tail[end + 1..];
        } else {
            match tail.chars().next() {
                Some(c) if c == '#' || c.is_ascii_alphanumeric() => {
                    let Some(len) = entity_len(tail) else {
                        return true;
                    };
                    rest = &tail[len..];
                }
                // A bare "&" is text.
                _ => rest = tail,
            }
        }
    }
    match blocks.as_slice() {
        [] => false,
        // Exactly one block around everything: it opens at the very start, closes at the
        // very end, with the same name.
        [(0, _, false, open), (_, end, true, close)] => !(*end == html.len() && open == close),
        _ => true,
    }
}

/// Where a tag's `>` is, skipping `>` inside single- or double-quoted attribute values.
/// `None` if the tag never closes.
fn tag_end(tail: &str) -> Option<usize> {
    // As HTML tokenizes it: a quote opens a value only right after `=` (spaces allowed).
    let mut quote: Option<char> = None;
    let mut after_eq = false;
    for (i, c) in tail.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') if after_eq => quote = Some(c),
            (None, '>') => return Some(i),
            _ => {}
        }
        if quote.is_none() && !html_space(c) {
            after_eq = c == '=';
        }
    }
    None
}

/// Length (after the `&`) of an entity `unescape` decodes, or `None`.
fn entity_len(tail: &str) -> Option<usize> {
    for named in ["nbsp;", "lt;", "gt;", "quot;", "amp;"] {
        if tail.starts_with(named) {
            return Some(named.len());
        }
    }
    let num = tail.strip_prefix('#')?;
    let end = num.find(';').filter(|e| *e <= 8)?;
    let n = &num[..end];
    let code = match n.strip_prefix(['x', 'X']) {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => n.parse().ok(),
    };
    code.and_then(char::from_u32)?;
    Some(1 + end + 1)
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    (1..=6)
        .contains(&hashes)
        .then(|| line[hashes..].strip_prefix(' '))
        .flatten()
        .map(|t| (hashes, t.trim()))
}

fn list_item(line: &str) -> Option<(bool, &str)> {
    for b in ["- ", "* ", "+ "] {
        if let Some(t) = line.strip_prefix(b) {
            return Some((false, t));
        }
    }
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits < 4 {
        let rest = &line[digits..];
        if let Some(t) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((true, t));
        }
    }
    None
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// HTML entities back to characters, numeric ones included (`&#10;`, `&#x2028;`).
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("&#") {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 2..];
        let end = tail.find(';').filter(|e| *e <= 8);
        let code = end.and_then(|e| {
            let n = &tail[..e];
            match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok(),
                None => n.parse().ok(),
            }
        });
        match (end, code.and_then(char::from_u32)) {
            (Some(e), Some(ch)) => {
                out.push(ch);
                rest = &tail[e + 1..];
            }
            _ => {
                out.push_str("&#");
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Inline Markdown → HTML: code, links, bold, italic (on escaped text).
fn inline(s: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let text = |from: usize, to: usize| chars[from..to].iter().collect::<String>();
    // What each search found last. The next one starts further on, so it finds the same or, after
    // none, none: a long line of marks that never close would else be read once for each of them.
    let mut found: [Option<Option<usize>>; 7] = [None; 7];
    let mut next = |kind: usize, from: usize, is: &dyn Fn(usize) -> bool| match found[kind] {
        Some(None) => None,
        Some(Some(j)) if j >= from => Some(j),
        _ => {
            let j = (from..chars.len()).find(|&j| is(j));
            found[kind] = Some(j);
            j
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '`'
            && let Some(j) = next(4, i + 1, &|j| chars[j] == '`')
        {
            out.push_str(&format!("<code>{}</code>", escape(&text(i + 1, j))));
            i = j + 1;
            continue;
        }
        if c == '['
            && let Some(close) = next(5, i + 1, &|j| chars[j] == ']')
            && chars.get(close + 1) == Some(&'(')
            && let Some(end) = next(6, close + 2, &|j| chars[j] == ')')
        {
            let url = text(close + 2, end);
            out.push_str(&format!(
                "<a href=\"{}\">{}</a>",
                escape(&url),
                inline(&text(i + 1, close))
            ));
            i = end + 1;
            continue;
        }
        let mut matched = false;
        for (kind, (mark, tag)) in [("**", "b"), ("__", "b"), ("*", "i"), ("_", "i")]
            .into_iter()
            .enumerate()
        {
            let m: Vec<char> = mark.chars().collect();
            if !chars[i..].starts_with(&m) {
                continue;
            }
            let start = i + m.len();
            // "_" inside words (snake_case) is not emphasis; nor is a marker before a space.
            if (mark.starts_with('_') && i > 0 && chars[i - 1].is_alphanumeric())
                || chars.get(start).is_none_or(|c| *c == ' ')
            {
                continue;
            }
            let end = next(kind, start + 1, &|j| {
                chars[j..].starts_with(&m) && chars[j - 1] != ' '
            });
            if let Some(j) = end {
                out.push_str(&format!("<{tag}>{}</{tag}>", inline(&text(start, j))));
                i = j + m.len();
                matched = true;
                break;
            }
        }
        if !matched {
            out.push_str(&escape(&c.to_string()));
            i += 1;
        }
    }
    out
}

/// Inline Markdown markers removed (for plain text).
fn strip_inline(s: &str) -> String {
    let html = inline(s);
    html_to_plain(&html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_lists_and_emphasis() {
        let md = "**Agenda**\n- Budget review\n- Hiring *plan*\n- Launch `date`\n\n## Notes\n1. One\n2. Two [link](https://x.y/?a=1&b=2)";
        let h = to_html(md);
        assert_eq!(
            h,
            "<p><b>Agenda</b></p><ul><li>Budget review</li><li>Hiring <i>plan</i></li><li>Launch <code>date</code></li></ul>\
             <h2>Notes</h2><ol><li>One</li><li>Two <a href=\"https://x.y/?a=1&amp;b=2\">link</a></li></ol>"
        );
        assert_eq!(
            to_plain(md),
            "Agenda\n• Budget review\n• Hiring plan\n• Launch date\n\nNotes\n1. One\n2. Two link"
        );
    }

    #[test]
    fn escapes_and_snake_case() {
        assert_eq!(to_html("a < b & c_d_e"), "<p>a &lt; b &amp; c_d_e</p>");
        assert_eq!(to_html("2 * 3 * 4"), "<p>2 * 3 * 4</p>");
        assert_eq!(
            to_html("```\nx < 1\n```"),
            "<pre><code>x &lt; 1\n</code></pre>"
        );
    }

    /// Each mark that never closes had the whole line read again: this took minutes.
    #[test]
    fn a_long_line_of_open_marks_is_read_once() {
        for open in ["*a ", "_a ", "[", "[]("] {
            let md = open.repeat(100_000);
            assert!(to_html(&md).len() <= md.len() + 20, "{open}");
        }
    }

    #[test]
    fn nested_list() {
        let h = to_html("- a\n  - b\n- c");
        assert_eq!(h, "<ul><li>a<ul><li>b</li></ul></li><li>c</li></ul>");
    }

    /// The policy checks this plain text for line breaks (Return can send in messaging
    /// apps): HTML blocks and <br> must show up as line breaks even with none in the source.
    #[test]
    fn html_blocks_are_line_breaks() {
        assert_eq!(html_to_plain("<p>hi</p><p>send</p>"), "hi\nsend");
        assert_eq!(html_to_plain("a<br>b<br/>c"), "a\nb\nc");
        assert_eq!(html_to_plain("<div>a</div><div>b</div>"), "a\nb");
        assert!(to_plain("a\n\nb").contains('\n'));
        // Numeric entities for line breaks are decoded, and kept at the end.
        assert_eq!(html_to_plain("a&#10;b&#x2028;"), "a\nb\u{2028}");
        assert_eq!(html_to_plain("hi&#13;\n"), "hi\r\n");
    }

    /// HTML a paste target may lay out with a line break the plain text doesn't show
    /// counts as one for the policy (fail closed).
    #[test]
    fn html_policy_text_fails_closed() {
        let breaks = |h: &str| html_policy_text(h).contains('\n');
        // A `>` in a quoted attribute, a trailing <br>, a trailing empty paragraph.
        for h in [
            "<a title='x>'><p>a</p><p>b</p></a>",
            "<span title=\"a>\"><div>x</div><div>y</div></span>",
            "hi<br>",
            "<b>a</b><br/>",
            "<p>hi</p><p></p>",
            "<p>a</p><p>b</p>",
        ] {
            assert!(breaks(h), "{h}");
        }
        assert!(!breaks("<p>hello</p>"));
        assert!(!breaks("<b>bold</b> and <i>it</i>"));
        for h in [
            "<section>hi</section><section>send now</section>",
            "<table><tr><td>a</td><td>b</td></tr></table>",
            "<dl><dt>a</dt><dd>b</dd></dl>",
            "<article>a</article>",
            "<header>a</header>b",
            "<figure>a</figure>",
            "<address>a</address>",
            "<details>a</details>",
            "<pre>a&NewLine;b</pre>",
            "<pre>a&#10b</pre>",
            "<pre>a&#0000000010;b</pre>",
            "<span style=\"display:block\">a</span>b",
            "<!-- x -->a",
            "a < b",
            "<p>a</p><p>b</p>",
            "a&#10;b",
        ] {
            assert!(breaks(h), "{h}");
        }
        for h in [
            "hi",
            "<b>hi</b> <i>there</i> <a href=\"https://x.y/?a=1&b=2\">link</a>",
            "<p>one paragraph</p>",
            "a &amp; b &lt;c&gt; &#39;d&#39; &nbsp;",
            "AT & T",
        ] {
            assert!(!breaks(h), "{h}");
        }
        // A block next to text, a lone block opener or closer, a rule: all line breaks.
        for h in [
            "hi<p></p>",
            "hi<hr>",
            "hi</p>",
            "<hr>",
            "<p>a</p>b",
            "<p>a</p> ",
            " <p>a</p>",
            "<p>a</div>",
            "<p/>a",
            "<p>a<p>b",
            "<p>a",
            "</p>a",
            "<li>a</li><li>b</li>",
        ] {
            assert!(breaks(h), "{h}");
        }
        // Tags are tokenized with ASCII whitespace only: a no-break or ideographic space is
        // part of the name (an unknown tag) or of an unquoted value.
        for h in [
            "<p\u{a0}>a</p>",
            "<b\u{3000}class=x>a</b>",
            "<span title=\u{a0}'x><p>a</p><p>b</p>'>",
            "<a title=\u{3000}\"x><hr>\">y</a>",
        ] {
            assert!(breaks(h), "{h:?}");
        }
        for h in [
            "<p><b>a</b> b</p>",
            "<li>x</li>",
            "<p class=\"x\">a &amp; b</p>",
            "<p\tclass=x>a</p>",
        ] {
            assert!(!breaks(h), "{h}");
        }
        // Markdown's own HTML is modeled: one line stays one line.
        assert!(!breaks(&to_html(
            "**Agenda** for `today`, see [x](https://x.y)"
        )));
    }

    #[test]
    fn html_plain() {
        assert_eq!(
            html_to_plain("<h1>T</h1><p>a &amp; b</p><ul><li>x</li><li>y</li></ul>"),
            "T\na & b\n• x\n• y"
        );
    }
}
