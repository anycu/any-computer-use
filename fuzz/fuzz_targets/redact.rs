//! A secret of a known kind, between separators in any text, never comes out of `redact`, whole or
//! as the half a cut left; one typed into a page is found by `sensitive_in`.
#![no_main]
use anycu_engine::{cut, keep_whole};
use anycu_policy::{fuzzing::sensitive_in, redact, secret_at};
use libfuzzer_sys::fuzz_target;

/// `n` characters of `set`, picked by `seed`.
fn pick(set: &[u8], seed: &[u8], n: usize) -> String {
    let at = |i: usize| seed[i % seed.len()] as usize + i * 7;
    (0..n).map(|i| set[at(i) % set.len()] as char).collect()
}

/// 16 digits with a right check digit, in fours with `gap` between them.
fn card(seed: &[u8], gap: &str) -> String {
    let mut d = format!("4{}", pick(b"0123456789", seed, 14));
    let sum: u32 = d
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let x = u32::from(b - b'0') * if i % 2 == 0 { 2 } else { 1 };
            x / 10 + x % 10
        })
        .sum();
    d.push(char::from(b'0' + ((10 - sum % 10) % 10) as u8));
    [&d[..4], &d[4..8], &d[8..12], &d[12..]].join(gap)
}

/// A German account with right check digits, in fours.
fn iban(seed: &[u8]) -> String {
    let account = pick(b"0123456789", seed, 18);
    let rest = format!("{account}131400")
        .bytes()
        .fold(0, |r, b| (r * 10 + u32::from(b - b'0')) % 97);
    let all = format!("DE{:02}{account}", 98 - rest);
    all.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The secret, and where in it what must stay hidden begins.
fn secret(kind: u8, seed: &[u8]) -> (String, usize) {
    let word = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let caps = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let w = |n| pick(word, seed, n);
    let key = |head: &str, tail: String| (format!("{head}{tail}"), head.len());
    match kind % 13 {
        0 => key("sk-ant-api03-", w(30)),
        1 => key("sk-", w(24)),
        2 => key("AKIA", pick(caps, seed, 16)),
        3 => key("ghp_", w(36)),
        4 => key("github_pat_", w(44)),
        5 => key("xoxb-", w(24)),
        6 => key("AIza", w(35)),
        7 => key("eyJ", format!("{}.{}.{}", w(20), w(24), w(30))),
        8 => (card(seed, ""), 0),
        9 => (card(seed, " "), 0),
        10 => (card(seed, "-"), 0),
        11 => key("", w(48)),
        _ => (iban(seed), 0),
    }
}

fuzz_target!(|input: (u8, u8, u8, [u8; 8], &str, &str)| {
    let (kind, gaps, max, seed, before, after) = input;
    keep_whole(secret_at);
    let (secret, body) = secret(kind, &seed);
    let gap = |n: u8| [" ", "\n", "\"", ": ", ", ", "(", "\t", ". "][(n % 8) as usize];
    let text = format!("{before}{}{secret}{}{after}", gap(gaps), gap(gaps >> 4));
    // (Not when the text around it says the same.)
    let half = &secret[body..body + 8];
    if text.matches(half).count() != 1 {
        return;
    }
    let iban = kind % 13 == 12; // Asked about when typed, not hidden when read.
    let shown = redact(&text);
    assert!(iban || !shown.contains(half), "{text:?} shows as {shown:?}");
    if kind % 13 != 11 {
        assert!(sensitive_in(&text).is_some(), "nothing found in {text:?}");
    }
    let short = redact(&cut(&text, max as usize));
    assert!(
        iban || !short.contains(half),
        "{text:?} cut to {max} shows as {short:?}"
    );
});
