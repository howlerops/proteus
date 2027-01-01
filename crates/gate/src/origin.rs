//! The addresses the gate answers on, written one way, and never two under one site.

use anyhow::{Context, Result, ensure};

fn local(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost") || host == "127.0.0.1"
}

/// `https://app.example.com`, however it was typed. Plain http is only for names on this machine.
pub fn read(text: &str) -> Result<String> {
    let text = text.trim();
    let (scheme, rest) = text.split_once("://").with_context(|| format!("{text} must start with https://"))?;
    let scheme = scheme.to_lowercase();
    let rest = rest.strip_suffix('/').unwrap_or(rest).to_lowercase();
    let (host, port) = rest.split_once(':').map_or((rest.as_str(), None), |(h, p)| (h, Some(p)));
    let name = |h: &str| !h.is_empty() && !h.starts_with(['.', '-']) && !h.ends_with('.') && h.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c));
    ensure!(name(host), "{text} must be an address with no path, such as https://app.example.com");
    ensure!(scheme == "https" || (scheme == "http" && local(host)), "{text} must use https");
    let port = port.map(|p| p.parse::<u16>().ok().filter(|p| *p > 0).with_context(|| format!("{text} has an odd port"))).transpose()?;
    let usual = if scheme == "https" { 443 } else { 80 };
    Ok(match port.filter(|p| *p != usual) {
        Some(p) => format!("{scheme}://{host}:{p}"),
        None => format!("{scheme}://{host}"),
    })
}

pub fn host(origin: &str) -> &str {
    origin.split_once("://").map_or(origin, |x| x.1)
}

/// Whether a `Host` header names this address.
pub fn is(origin: &str, header: &str) -> bool {
    let usual = if origin.starts_with("https://") { ":443" } else { ":80" };
    let h = header.to_lowercase();
    h.strip_suffix(usual).unwrap_or(&h) == host(origin)
}

/// The path of a page, made safe to put after an address or in a link. The app's page says where it was,
/// so this may hold anything: it always starts with one slash, and everything that isn't plainly part
/// of a path is written as a number. What follows a `?` or a `#` is left out.
pub fn path(route: &str) -> String {
    let route = route.split(['?', '#']).next().unwrap_or("");
    let rest = if route.starts_with('/') { route.trim_start_matches(['/', '\\']) } else { "" };
    let fine = |b: u8| b.is_ascii_alphanumeric() || b"/-._~%!$&'()*+,;=:@".contains(&b);
    std::iter::once("/".to_string()).chain(rest.bytes().map(|b| if fine(b) { (b as char).to_string() } else { format!("%{b:02X}") })).collect()
}

/// Browsers treat names under one domain as one site, and let their cookies and pages mix.
pub fn apart(a: &str, b: &str) -> Result<()> {
    let bare = |o: &str| host(o).split(':').next().unwrap_or("").to_string();
    let (x, y) = (bare(a), bare(b));
    let site = |h: &str| if local(h) { h.to_string() } else { psl::domain_str(h).unwrap_or(h).to_string() };
    ensure!(site(&x) != site(&y), "{a} and {b} are one site to a browser. Use names under two different domains");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_never_leaves_its_address() {
        for (route, safe) in [
            ("/customers/c1", "/customers/c1"),
            ("/a%20b/é", "/a%20b/%C3%A9"),
            ("/a?next=//evil.example#x", "/a"),
            ("", "/"),
            ("customers", "/"),
            ("//evil.example/x", "/evil.example/x"),
            ("/\\evil.example", "/evil.example"),
            ("/\\/\\evil.example", "/evil.example"),
            ("\\\\evil.example", "/"),
            ("https://evil.example", "/"),
            ("javascript:alert(1)", "/"),
            ("/\t/evil.example", "/%09/evil.example"),
            ("/a\r\nset-cookie: x=1", "/a%0D%0Aset-cookie:%20x=1"),
            ("/\"><script>", "/%22%3E%3Cscript%3E"),
            ("/a\\b", "/a%5Cb"),
            ("/\u{202e}x", "/%E2%80%AEx"),
        ] {
            assert_eq!(path(route), safe, "{route:?}");
            // And as a browser would put it together.
            let whole: axum::http::Uri = format!("https://preview.example{}", path(route)).parse().unwrap();
            assert_eq!(whole.host(), Some("preview.example"), "{route:?}");
        }
    }

    #[test]
    fn one_way_to_write_an_address() {
        for (a, b) in [
            ("https://APP.example.com:443/", "https://app.example.com"),
            ("https://app.example.com:8443", "https://app.example.com:8443"),
            ("http://localhost:4400", "http://localhost:4400"),
        ] {
            assert_eq!(read(a).unwrap(), b);
        }
        for bad in [
            "app.example.com",
            "http://app.example.com",
            "http://localhost.example.com",
            "ftp://x.example",
            "https://",
            "https://a/b",
            "https://a?x",
            "https://a#x",
            "https://u@a",
            "https://a:0",
            "https://a:x",
            "https://a b",
            "https://.a",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
        assert!(is("https://a.example", "A.example:443") && is("http://a.localhost:81", "a.localhost:81"));
        assert!(!is("https://a.example", "a.example:80") && !is("https://a.example", "xa.example") && !is("https://a.example", ""));
    }

    #[test]
    fn two_sites() {
        assert!(apart("https://app.example.com", "https://proteus.example.net").is_ok());
        assert!(apart("https://one.co.uk", "https://two.co.uk").is_ok());
        assert!(apart("http://app.localhost:1", "http://gate.localhost:1").is_ok());
        for (a, b) in [
            ("https://app.example.com", "https://gate.example.com"),
            ("https://example.com", "https://example.com:8443"),
            ("https://a.b.co.uk", "https://b.co.uk"),
        ] {
            assert!(apart(a, b).is_err(), "{a} {b}");
        }
    }
}
