//! `to_html` writes only its own tags, each closed in order, whatever the text says, and neither
//! runs away with a long text nor blows it up.
#![no_main]
use anycu_engine::markdown::to_html;
use libfuzzer_sys::fuzz_target;

const TAGS: [&str; 18] = [
    "p",
    "b",
    "i",
    "a",
    "code",
    "pre",
    "ul",
    "ol",
    "li",
    "blockquote",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "br",
    "hr",
];

fn well_formed(html: &str) -> Result<(), String> {
    let mut open = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        if rest[..i].contains(['>', '"']) {
            return Err(format!("not escaped: {:?}", &rest[..i]));
        }
        let end = i + rest[i..].find('>').ok_or("a tag that never ends")?;
        let tag = &rest[i + 1..end];
        rest = &rest[end + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            if open.pop() != Some(name) {
                return Err(format!("</{name}> closes another tag"));
            }
        } else if let Some(href) = tag.strip_prefix("a href=\"") {
            let href = href.strip_suffix('"').ok_or("an address that never ends")?;
            if href.contains(['"', '<']) {
                return Err(format!("not escaped: {href:?}"));
            }
            open.push("a");
        } else if !TAGS.contains(&tag) {
            return Err(format!("not its own tag: {tag:?}"));
        } else if !["br", "hr"].contains(&tag) {
            open.push(tag);
        }
    }
    if rest.contains(['>', '"']) || !open.is_empty() {
        return Err(format!("left open or not escaped: {open:?} {rest:?}"));
    }
    Ok(())
}

fuzz_target!(|md: &str| {
    // Once as it is, once over and over on one line and on many, for what grows with the length
    // (`-timeout` ends what takes too long).
    let many = 4_000 / md.len().max(1);
    for md in [
        md.to_string(),
        md.repeat(many),
        format!("{md}\n").repeat(many),
    ] {
        let html = to_html(&md);
        if let Err(e) = well_formed(&html) {
            panic!("{e} in {html:?} from {md:?}");
        }
        assert!(
            html.len() <= 32 * md.len() + 32,
            "{} bytes became {}",
            md.len(),
            html.len()
        );
    }
});
