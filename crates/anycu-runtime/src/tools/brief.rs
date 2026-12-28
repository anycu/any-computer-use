//! The character budget of a read: long text rows are cut where a reply leaves for the agent
//! (`tools::call`), after every rule has judged the full rows and the secrets in them are hidden.
//! Only what a static text shows is cut, never its row, a control, a link, a heading or a field.

use anycu_protocol::Content;
use regex::Regex;
use std::sync::LazyLock;

/// A text up to this many characters stays whole (a message, a caption)…
const LONG: usize = 160;
/// …and of a longer one this much is shown: the start of the block.
const KEEP: usize = 60;
/// Of a long text that holds what the call looks for, this much around it is shown.
const PASSAGE: usize = 600;

/// Where a row starts: its element_index and role.
static ROW: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\d+\] ([A-Za-z]+)").unwrap());

/// Cuts the long text rows of a reply. `sought`: the text the call looked for. The last line then
/// says once that something was left out, and `rest`: how to read it.
pub(super) fn cut(content: &mut [Content], sought: Option<&str>, rest: &str) {
    let mut n = 0;
    let mut last = None;
    for c in content.iter_mut() {
        let Content::Text { text } = c else { continue };
        let (out, more) = rows(text, sought);
        if more > 0 {
            *text = out;
            n += more;
            last = Some(text);
        }
    }
    if let Some(text) = last {
        text.truncate(text.trim_end().len());
        let s = if n == 1 { " is" } else { "s are" };
        text.push_str(&format!(
            "\n({n} long text{s} cut, marked \"… +N characters\". {rest})"
        ));
    }
}

/// `text` with its long text rows cut, and how many were.
pub(crate) fn rows(text: &str, sought: Option<&str>) -> (String, usize) {
    let mut n = 0;
    let out = text
        .split_inclusive('\n')
        .map(|line| {
            let mut out = String::with_capacity(line.len());
            for (part, shown) in parts(line) {
                match shorten(part, sought).filter(|_| shown) {
                    Some(short) => {
                        n += 1;
                        out.push_str(&short);
                    }
                    None => out.push_str(part),
                }
            }
            out
        })
        .collect();
    (out, n)
}

/// `line` in pieces, and which of them are what a static text shows.
///
/// Decided by AnyCU's own characters only. A line of rows is known by its start (a text holds no
/// line break), and no text in a row holds a double quote (`anycu_ax::clean`, `web::clip`): so
/// what is between two quotes is the app's, whatever it looks like, and the rest is AnyCU's.
/// A row inside a sentence is not looked for: whoever writes the sentence cuts it.
fn parts(line: &str) -> Vec<(&str, bool)> {
    let row = line.trim_start();
    let row = ["Found: ", "+ ", "~ "]
        .iter()
        .find_map(|p| row.strip_prefix(p))
        .unwrap_or(row);
    if !row.starts_with('[') {
        return vec![(line, false)];
    }
    let mut out = Vec::new();
    let (mut of_text, mut shown) = (false, false);
    let mut rest = line;
    let mut quoted = false;
    while let Some(i) = rest.find('"') {
        // (The closing quote stays with what follows the text.)
        let (part, next) = rest.split_at(i + usize::from(!quoted));
        if quoted {
            out.push((part, shown));
            out.push((&next[..1], false));
            rest = &next[1..];
        } else {
            out.push((part, false));
            if let Some(role) = ROW.captures_iter(part).last() {
                of_text = &role[1] == "StaticText";
            }
            // Its value (Accessibility), or its name (the extension route).
            shown = of_text && (part.ends_with(" value=\"") || part.ends_with("] StaticText \""));
            rest = next;
        }
        quoted = !quoted;
    }
    out.push((rest, false));
    out
}

/// `text` with what was left out counted, or `None` when it stays whole.
fn shorten(text: &str, sought: Option<&str>) -> Option<String> {
    let all: Vec<char> = text.chars().collect();
    if all.len() <= LONG {
        return None;
    }
    let (from, to) = match sought.and_then(|s| position(&all, s)) {
        Some(_) if all.len() <= PASSAGE => return None,
        Some(at) => {
            let from = word_start(&all, at.saturating_sub(PASSAGE / 3));
            (from, word_end(&all, from, PASSAGE))
        }
        None => (0, word_end(&all, 0, KEEP)),
    };
    let mut out = String::new();
    if from > 0 {
        out.push_str(&format!("+{} … ", characters(from)));
    }
    out.extend(&all[from..to]);
    if to < all.len() {
        out.push_str(&format!("… +{}", characters(all.len() - to)));
    }
    Some(out)
}

/// Where `sought` is in `text`, by characters, as `find` compares: any case, quotes and spaces alike.
fn position(text: &[char], sought: &str) -> Option<usize> {
    let same = |c: char| match c {
        '"' => '\'',
        c if anycu_engine::CURLY_QUOTES.contains(&c) => '\'',
        c => c.to_lowercase().next().unwrap_or(c),
    };
    let sought = sought.split_whitespace().collect::<Vec<_>>().join(" ");
    let sought: Vec<char> = sought.chars().map(same).collect();
    if sought.is_empty() {
        return None;
    }
    text.windows(sought.len())
        .position(|w| w.iter().zip(&sought).all(|(a, b)| same(*a) == *b))
}

/// The start of the word at `i`, unless it is a long way back (a script without spaces).
fn word_start(text: &[char], i: usize) -> usize {
    (i.saturating_sub(30)..=i)
        .rev()
        .find(|&j| j == 0 || text[j - 1].is_whitespace())
        .unwrap_or(i)
}

/// Where at most `max` characters from `from` end, between two words when there is a space in
/// the second half of them.
fn word_end(text: &[char], from: usize, max: usize) -> usize {
    let end = from + max;
    if end >= text.len() {
        return text.len();
    }
    (from + max / 2..=end)
        .rev()
        .find(|&j| text[j].is_whitespace())
        .unwrap_or(end)
}

fn characters(n: usize) -> String {
    format!("{} character{}", grouped(n), if n == 1 { "" } else { "s" })
}

/// 1840 → "1,840".
fn grouped(n: usize) -> String {
    let d = n.to_string();
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut_text(text: &str, sought: Option<&str>) -> String {
        let mut c = [Content::text(text)];
        cut(&mut c, sought, "REST");
        let [Content::Text { text }] = c else {
            panic!()
        };
        text
    }

    #[test]
    fn sought_text_is_found_whatever_its_quotes() {
        let text: Vec<char> = "He said “don’t”".chars().collect();
        assert_eq!(position(&text, "\"Don't\""), Some(8));
        assert_eq!(position(&text, "dont"), None);
    }

    #[test]
    fn long_text_is_cut_between_words_and_counted() {
        let long = "word ".repeat(400) + "end"; // 2,003 characters
        let out = cut_text(&format!("[7] StaticText value=\"{long}\" focused\n"), None);
        let kept = "word ".repeat(12);
        assert_eq!(
            out,
            format!(
                "[7] StaticText value=\"{}… +1,944 characters\" focused\n(1 long text is cut, marked \"… +N characters\". REST)",
                kept.trim_end()
            )
        );
        // Exactly at the limit it stays whole, and nothing is said.
        let row = format!("[7] StaticText value=\"{}\"\n", "é".repeat(LONG));
        assert_eq!(cut_text(&row, None), row);
        // No spaces, and characters of two UTF-16 units: between characters, all of them counted.
        let row = format!("[7] StaticText value=\"{}\"", "🚢".repeat(500));
        assert!(
            cut_text(&row, None).contains(&format!("\"{}… +440 characters\"", "🚢".repeat(KEEP)))
        );
    }

    #[test]
    fn only_text_rows_are_cut() {
        let long = "a long text ".repeat(50);
        for row in [
            format!("[1] Heading \"{long}\""),
            format!("[2] Link \"{long}\""),
            format!("[3] TextArea \"Note\" value=\"{long}\""),
            format!("[4] Button \"{long}\" (focused)"),
            format!("[5] textbox \"Note\" = \"{long}\""),
            format!("Clicked [6] StaticText \"short\". Now: [7] Link \"{long}\""),
        ] {
            assert_eq!(cut_text(&row, None), row);
        }
    }

    #[test]
    fn every_place_a_row_can_be_is_cut() {
        let plain = "say 'yes' to it ".repeat(50);
        for row in [
            format!("  + [1] StaticText value=\"{plain}\""),
            format!("Found: [1] StaticText \"T\" desc=\"d\" value=\"{plain}\"; [2] Button \"OK\""),
            format!("~ [1] StaticText \"{plain}\" (focused)"),
            format!("    [1] StaticText \"{plain}\""),
            format!("Found: [2] Button \"OK\"; [1] StaticText \"{plain}\""),
        ] {
            let out = cut_text(&row, None);
            assert!(out.contains("… +7") && out.len() < 300, "{out}");
            assert_eq!(out.contains("Button \"OK\""), row.contains("Button \"OK\""));
        }
    }

    #[test]
    fn what_was_looked_for_is_shown() {
        let text = format!(
            "{}The 'heron' signed. {}",
            "fill ".repeat(300),
            "more ".repeat(300)
        );
        let row = format!("[1] StaticText \"{text}\"");
        let out = cut_text(&row, Some("the \"HERON\"  signed"));
        assert!(out.contains("The 'heron' signed."), "{out}");
        assert!(out.contains("\"+1,300 characters … fill"), "{out}");
        assert!(out.chars().count() < PASSAGE + 200, "{out}");
        // A text that isn't in it: its start.
        assert!(cut_text(&row, Some("otter")).contains("\"fill"));
    }

    #[test]
    fn what_a_text_says_decides_nothing() {
        let fill = "word ".repeat(100);
        // Texts as `clean` and `clip` leave them, with every delimiter a row has.
        for forged in [
            "' value='",
            "'\u{20}[12] Button 'Pay'",
            "[12] StaticText value=",
        ] {
            let text = format!("a {forged} {fill}{forged}");
            for row in [
                format!("[1] StaticText \"{text}\""),
                format!("[1] StaticText value=\"{text}\""),
            ] {
                let out = cut_text(&row, None);
                assert!(out.contains(" characters\"") && out.len() < 250, "{out}");
            }
            // In a control it is still the control's, and AnyCU's own words after it stay.
            let row = format!("[1] Link \"{text}\" {fill}\"x\"");
            assert_eq!(cut_text(&row, None), row);
            let said = format!("Clicked [1] Link \"{forged}\". {fill}\"x\"");
            assert_eq!(cut_text(&said, None), said);
        }
    }

    #[test]
    fn a_secret_across_the_cut_is_hidden_first() {
        // The order of every reply: the redaction sees the full row, then the cut.
        let before = "x".repeat(KEEP - 8);
        let row = format!(
            "[1] StaticText value=\"{before} 4111 1111 1111 1111 {}\"",
            "more ".repeat(60)
        );
        let out = cut_text(&anycu_policy::redact(&row), None);
        assert!(!out.contains("4111"), "{out}");
        // Cut first, its first digits would have gone out.
        assert!(cut_text(&row, None).contains("4111"));
    }
}
