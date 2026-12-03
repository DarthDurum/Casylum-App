//! The shared HTTP client, and readable network errors.
//!
//! Every request (providers, model lists, MCP, OAuth) goes through this client,
//! so a machine-specific network problem shows up everywhere at once. Two
//! things matter on such machines:
//! - Trust the OS certificate store, not just the bundled Mozilla roots.
//!   Antivirus HTTPS scanning (Kaspersky, Avast, ESET, Bitdefender…) and
//!   company proxies re-sign traffic with their own root, which they add to
//!   the OS store only.
//! - Use the system proxy (Windows Internet Options, macOS settings), not only
//!   the HTTP(S)_PROXY variables.

use std::time::Duration;

pub fn client() -> reqwest::Client {
    let base = || {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .user_agent(concat!("Casylum/", env!("CARGO_PKG_VERSION")))
    };
    // Building fails only if the OS store has certificates but none parse;
    // fall back to the bundled roots rather than not starting at all.
    base()
        .build()
        .or_else(|_| base().tls_built_in_native_certs(false).build())
        .expect("http client")
}

/// The whole error chain on one line, plus a hint when the cause is a
/// network problem on this machine. `error sending request for url (…)`
/// alone tells the user nothing.
pub fn describe(err: &anyhow::Error) -> String {
    let full = format!("{err:#}");
    match hint(&full) {
        Some(h) => format!("{full}\n\n{h}"),
        None => full,
    }
}

fn hint(msg: &str) -> Option<&'static str> {
    let m = msg.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| m.contains(w));
    if has(&["certificate", "unknownissuer", "unknown issuer", "badsignature", "invalid peer", "handshake"]) {
        Some("The secure connection could not be verified. This usually means antivirus HTTPS/SSL scanning, a company proxy or a wrong system clock. Check the date and time, or turn off HTTPS scanning in the antivirus for Casylum.")
    } else if has(&["dns error", "failed to lookup", "no such host", "name or service not known", "nodename nor servname"]) {
        Some("The server's name could not be resolved. Check the internet connection, DNS settings or VPN.")
    } else if has(&["proxy"]) {
        Some("The system proxy refused the connection. Check the proxy settings.")
    } else if has(&["timed out", "operation timed out", "deadline has elapsed"]) {
        Some("The connection timed out. A firewall, antivirus or VPN may be blocking Casylum.")
    } else if has(&["connection refused", "connection reset", "forcibly closed", "access permissions", "os error 10013", "os error 10054", "os error 10061"]) {
        Some("The connection was blocked or dropped. A firewall, antivirus or VPN may be blocking Casylum.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds() {
        let _ = client();
    }

    #[tokio::test]
    async fn shows_the_cause() {
        // Nothing listens on port 1.
        let err = client().get("http://127.0.0.1:1/").send().await.unwrap_err();
        let msg = describe(&anyhow::Error::new(err));
        assert!(msg.contains("error sending request"), "{msg}");
        assert!(msg.len() > "error sending request for url (http://127.0.0.1:1/)".len(), "{msg}");
    }

    #[test]
    fn hints() {
        assert!(hint("invalid peer certificate: UnknownIssuer").unwrap().contains("antivirus"));
        assert!(hint("dns error: failed to lookup address information").unwrap().contains("resolved"));
        assert!(hint("model not found").is_none());
    }
}
