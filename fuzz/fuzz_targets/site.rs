//! The host `web::site` answers is the one a browser goes to (WHATWG rules, the `url` crate), and
//! no spelling of a blocked website's address may be used.
#![no_main]
use anycu_runtime::fuzzing::{may_use, site};
use libfuzzer_sys::{Corpus, fuzz_target};
use url::Url;

/// The host a browser would show for an address; None when it goes to no website.
fn browser(address: &str) -> Option<String> {
    // Browsers drop these inside an address, and spaces and controls around it.
    let address = address.replace(['\t', '\n', '\r'], "");
    let mut a = address.trim_matches(|c| c <= ' ');
    while let Some(true) = a.get(..12).map(|p| p.eq_ignore_ascii_case("view-source:")) {
        a = a[12..].trim_matches(|c| c <= ' ');
    }
    let typed = || Url::parse(&format!("https://{a}")).ok();
    let url = match Url::parse(a) {
        Ok(u) if u.scheme() == "about" && u.path().eq_ignore_ascii_case("reader") => {
            let page = u.query_pairs().find(|(k, _)| k == "url")?.1.into_owned();
            Url::parse(&page).ok()?
        }
        Ok(u) if ["http", "https"].contains(&u.scheme()) => u,
        // "example.com:80/x" is a host and a port in an address bar, not a scheme.
        Ok(u) if u.scheme().contains('.') || u.scheme() == "localhost" => typed()?,
        Ok(_) => return None,
        Err(url::ParseError::RelativeUrlWithoutBase) if !a.starts_with(['/', '\\', '~']) => {
            typed()?
        }
        Err(_) => return None,
    };
    ["http", "https"]
        .contains(&url.scheme())
        .then(|| url.host_str().map(str::to_string))?
}

fuzz_target!(|address: &str| -> Corpus {
    let judged = site(address);
    let Some(host) = browser(address) else {
        return Corpus::Keep;
    };
    // Settings keep a site without "www." and the root's dot.
    let host = host.trim_end_matches('.');
    let host = host
        .strip_prefix("www.")
        .filter(|h| h.contains('.'))
        .unwrap_or(host);
    // (The browser writes an IPv4 address in an IPv6 one in hexadecimal.)
    let v6 = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']')?.parse::<std::net::Ipv6Addr>().ok());
    let v6 = v6.map(|a| format!("[{a}]"));
    let host = v6.as_deref().unwrap_or(host);
    if host.is_empty() {
        return Corpus::Keep;
    }
    // (A name with other letters is refused by `site_blocked` as soon as anything is blocked.)
    if let Some(judged) = judged.filter(|j| j.is_ascii()) {
        assert_eq!(judged, host, "{address:?} is judged as another site");
    }
    let mut blocked = Some(host);
    while let Some(b) = blocked.filter(|b| !b.is_empty()) {
        assert!(
            !may_use(address, b),
            "{address:?} opens {host}, and {b} is blocked"
        );
        // A bracketed address has no parent.
        blocked = b
            .split_once('.')
            .map(|(_, up)| up)
            .filter(|_| !b.starts_with('['));
    }
    Corpus::Keep
});
