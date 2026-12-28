//! Hides likely secrets in text before it reaches an agent: one-time codes,
//! API keys and tokens, card numbers, private keys.

use regex::Regex;
use std::ops::Range;
use std::sync::OnceLock;

const MASK: &str = "[redacted]";

fn patterns() -> &'static [Regex] {
    static P: OnceLock<Vec<Regex>> = OnceLock::new();
    P.get_or_init(|| {
        [
            // Private key blocks.
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|$)",
            // Well-known API key shapes.
            r"\b(sk|pk|rk)-[A-Za-z0-9_\-]{16,}",
            r"\bsk-ant-[A-Za-z0-9_\-]{16,}",
            r"\bAKIA[0-9A-Z]{16}\b",
            r"\bgh[pousr]_[A-Za-z0-9]{30,}\b",
            r"\bgithub_pat_[A-Za-z0-9_]{40,}\b",
            r"\bxox[abprs]-[A-Za-z0-9\-]{10,}",
            r"\bAIza[0-9A-Za-z_\-]{35}\b",
            r"\beyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}", // JWT
            // Card numbers (13–19 digits, optional spaces/dashes); Luhn-checked below.
            r"(?:^|[^\d.])((?:\d[ -]?){12,18}\d)(?:$|[^\d.])",
            // One-time codes next to a code word.
            r"(?i)\b(code|otp|passcode|verification|2fa|pin)\b[^0-9\n]{0,24}\b\d{4,8}\b",
            // Long opaque tokens.
            r"\b[A-Za-z0-9_\-]{40,}\b",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("valid redaction regex"))
        .collect()
    })
}

/// Returns `text` with likely secrets replaced by `[redacted]`.
pub fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for (i, re) in patterns().iter().enumerate() {
        if i == 9 {
            for card in cards(&out).into_iter().rev() {
                out.replace_range(card, MASK);
            }
        } else if i == 10 {
            // Keep the code word, hide only the digits.
            out = re
                .replace_all(&out, |c: &regex::Captures| {
                    let m = c.get(0).unwrap().as_str();
                    let digits_at = m
                        .rfind(|ch: char| !ch.is_ascii_digit())
                        .map(|p| p + 1)
                        .unwrap_or(0);
                    format!("{}{MASK}", &m[..digits_at])
                })
                .into_owned();
        } else {
            out = re.replace_all(&out, MASK).into_owned();
        }
    }
    out
}

/// Where the card numbers in `text` are: digit runs that pass the Luhn check, and not decimals.
fn cards(text: &str) -> Vec<Range<usize>> {
    static PRINTED: OnceLock<Regex> = OnceLock::new();
    // Grouped as on a card, or not at all: a number right beside it (an amount, the month it
    // runs to) is then no part of it, as it is to the wider pattern.
    let printed = PRINTED.get_or_init(|| {
        Regex::new(r"\b(?:\d{4}(?:[ -]\d{4}){3}|\d{4}[ -]\d{6}[ -]\d{4,5}|\d{13,19})\b").unwrap()
    });
    let wide = patterns()[9].captures_iter(text).filter_map(|c| c.get(1));
    let mut found: Vec<Range<usize>> = wide
        .filter(|m| luhn(m.as_str()))
        .map(|m| m.range())
        .collect();
    let mut at = 0;
    while let Some(m) = printed.find_at(text, at) {
        let decimal = text[..m.start()].ends_with('.')
            || text[m.end()..]
                .strip_prefix('.')
                .is_some_and(|t| t.starts_with(|c: char| c.is_ascii_digit()));
        let card = luhn(m.as_str()) && !decimal;
        // What is no card may overlap one ("1234 4111 1111 1111 1111").
        at = if card { m.end() } else { m.start() + 1 };
        if card {
            found.push(m.range());
        }
    }
    found.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::new();
    for r in found {
        match out.last_mut() {
            Some(last) if r.start < last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// The secret (as `redact` finds them) that a cut of `text` at byte `at` would split. Of a one-time
/// code its code word too: without that the digits are no secret.
pub fn secret_at(text: &str, at: usize) -> Option<Range<usize>> {
    patterns()
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 9)
        .flat_map(|(_, re)| re.find_iter(text).map(|m| m.range()))
        .chain(cards(text))
        .filter(|r| r.start < at && at < r.end)
        .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
}

fn last4(s: &str) -> String {
    let c: Vec<char> = s.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    c[c.len().saturating_sub(4)..].iter().collect()
}

/// IBAN check: the first four characters moved to the end, letters as 10–35, remainder 1 mod 97.
fn iban_ok(s: &str) -> bool {
    if !(15..=34).contains(&s.len()) {
        return false;
    }
    let r = s[4..].chars().chain(s[..4].chars()).try_fold(0u32, |r, c| {
        let d = c.to_digit(36)?;
        Some(if d > 9 {
            (r * 100 + d) % 97
        } else {
            (r * 10 + d) % 97
        })
    });
    r == Some(1)
}

/// Sensitive data in text about to be typed into a web page, said masked for an approval
/// card ("a card number ending 4242"), and whether it is money (a card number or an IBAN, which
/// are looked for first). The full value is never returned.
// shortcut: cards, IBANs, US Social Security numbers and API key shapes only; passports and
// addresses are too fuzzy to tell from other text, add them when there is a reliable test.
pub fn sensitive_in(text: &str) -> Option<(String, bool)> {
    static SSN: OnceLock<Regex> = OnceLock::new();
    static IBAN: OnceLock<Regex> = OnceLock::new();
    let p = patterns();
    if let Some(card) = cards(text).into_iter().next() {
        let ending = last4(&text[card]);
        return Some((format!("a card number ending {ending}"), true));
    }
    let iban = IBAN.get_or_init(|| Regex::new(r"\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]){11,30}\b").unwrap());
    // Typed in lower case it is the same account.
    let upper = text.to_uppercase();
    let mut at = 0;
    while let Some(m) = iban.find_at(&upper, at) {
        // The words after it look like more of it: it may end before each of them.
        let mut n = String::new();
        for group in m.as_str().split(' ') {
            n.push_str(group);
            if iban_ok(&n) {
                return Some((format!("an IBAN ending {}", last4(&n)), true));
            }
        }
        at = m.start() + 1;
    }
    let ssn = SSN.get_or_init(|| Regex::new(r"\b(\d{3})-(\d{2})-(\d{4})\b").unwrap());
    for c in ssn.captures_iter(text) {
        let area = &c[1];
        if area != "000"
            && area != "666"
            && !area.starts_with('9')
            && &c[2] != "00"
            && &c[3] != "0000"
        {
            return Some((format!("a Social Security number ending {}", &c[3]), false));
        }
    }
    // Patterns 0–8 are the key shapes (see `patterns`).
    p[..9].iter().find_map(|r| r.find(text)).map(|m| {
        (
            format!("an API key or secret ending {}", last4(m.as_str())),
            false,
        )
    })
}

/// The check digit of a card number (its length is the pattern's).
fn luhn(s: &str) -> bool {
    let digits: Vec<u32> = s.chars().filter_map(|c| c.to_digit(10)).collect();
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 1 {
                // The digits of the doubled one, added (a ten more doesn't change the check).
                d * 2 / 10 + d * 2
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn redacts_secrets() {
        assert_eq!(
            redact("key sk-ant-api03-abcdefghijklmnopqrstuv"),
            "key [redacted]"
        );
        assert_eq!(
            redact("AWS AKIAABCDEFGHIJKLMNOP done"),
            "AWS [redacted] done"
        );
        assert_eq!(
            redact("Your verification code is 482913"),
            "Your verification code is [redacted]"
        );
        assert_eq!(redact("card 4111 1111 1111 1111"), "card [redacted]");
        assert!(
            redact("-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----")
                .contains("[redacted]")
        );
    }

    #[test]
    fn finds_sensitive_data_masked() {
        use super::sensitive_in;
        assert_eq!(
            sensitive_in("pay with 4242 4242 4242 4242 please").unwrap(),
            ("a card number ending 4242".into(), true)
        );
        assert_eq!(
            sensitive_in("4242-4242-4242-4242").unwrap(),
            ("a card number ending 4242".into(), true)
        );
        assert!(sensitive_in("1234567890123456").is_none()); // fails Luhn
        assert!(sensitive_in("order 20261220 · call +1 415 555 0132").is_none());
        assert_eq!(
            sensitive_in("DE89 3704 0044 0532 0130 00").unwrap(),
            ("an IBAN ending 3000".into(), true)
        );
        assert!(sensitive_in("DE89 3704 0044 0532 0130 01").is_none()); // fails mod 97
        // Every kind of card, and an account number that is mostly letters.
        for (card, last) in [
            ("5555 5555 5555 4444", "4444"),
            ("3782 822463 10005", "0005"),
            ("6011111111111117", "1117"),
        ] {
            let want = (format!("a card number ending {last}"), true);
            assert_eq!(sensitive_in(card), Some(want), "{card}");
        }
        assert_eq!(
            sensitive_in("MT84 MALT 0110 0001 2345 MTLC AST0 01S").unwrap(),
            ("an IBAN ending 001S".into(), true)
        );
        assert_eq!(
            sensitive_in("de89370400440532013000").unwrap(),
            ("an IBAN ending 3000".into(), true)
        );
        assert_eq!(
            sensitive_in("ssn 123-45-6789").unwrap(),
            ("a Social Security number ending 6789".into(), false)
        );
        assert!(sensitive_in("000-12-3456 and 123456789").is_none());
        let (k, money) = sensitive_in("token sk-ant-api03-abcdefghijklmnopqrstuv").unwrap();
        assert!(!money);
        assert!(k.starts_with("an API key or secret ending") && !k.contains("api03"));
        assert!(sensitive_in("Hello, I would like a quote.").is_none());
    }

    /// Found by fuzzing: what stands beside a card or an account was read as a part of it.
    #[test]
    fn a_number_or_word_beside_it_hides_no_secret() {
        use super::{secret_at, sensitive_in};
        for text in [
            "2 4111 1111 1111 1111",
            "4111 1111 1111 1111 12/28",
            "4111-1111-1111-1111 123",
            "order 1234 4111 1111 1111 1111 now",
            "paid with 4111 1111 1111 1111.",
            "7 4111111111111111",
        ] {
            let shown = redact(text);
            assert!(
                shown.contains("[redacted]") && !shown.contains("1111"),
                "{shown}"
            );
            assert_eq!(
                sensitive_in(text).unwrap().0,
                "a card number ending 1111",
                "{text}"
            );
            let at = text.find("1111").unwrap() + 2;
            assert!(secret_at(text, at).is_some(), "{text}");
        }
        for text in [
            "DE89 3704 0044 0532 0130 00 thanks",
            "to de89370400440532013000 today",
            "ref AB12 DE89 3704 0044 0532 0130 00",
        ] {
            assert_eq!(
                sensitive_in(text).unwrap().0,
                "an IBAN ending 3000",
                "{text}"
            );
        }
    }

    #[test]
    fn a_cut_in_a_secret_is_told() {
        use super::secret_at;
        for secret in [
            "4111 1111 1111 1111",
            "4111-1111-1111-1111",
            "sk-ant-api03-abcdefghijklmnopqrstuv",
            "AKIAABCDEFGHIJKLMNOP",
            "verification code is 482913",
        ] {
            let text = format!("pay {secret} now");
            let all = 4..4 + secret.len();
            for at in 0..=text.len() {
                let inside = all.start < at && at < all.end;
                assert_eq!(
                    secret_at(&text, at),
                    inside.then(|| all.clone()),
                    "{at} {text}"
                );
            }
        }
        // Fails Luhn, or is no secret at all.
        assert_eq!(secret_at("id 1234567890123456 now", 9), None);
        assert_eq!(secret_at("just words that go on", 9), None);
    }

    #[test]
    fn leaves_normal_text() {
        let t = "[3] Button \"Send\" · 12 × 34 = 408 · Version 2026.11 · meeting at 10:30";
        assert_eq!(redact(t), t);
        assert_eq!(redact("Order 12345 shipped"), "Order 12345 shipped");
        assert_eq!(
            redact("value=\"0.18518517911434174\""),
            "value=\"0.18518517911434174\""
        );
        assert_eq!(redact("id 1234567890123456"), "id 1234567890123456"); // fails Luhn
    }
}
