//! Failed navigations of a browser tab, as the `browser://<tab>` event the frontend's `browserLoad.ts` reads.
//!
//! wry reports `Started`/`Finished` only, so a refused connection, an unknown host, a bad certificate or an empty
//! error response would leave the tab blank. Each system's own signal is hooked (`browser_fail_mac.rs`: WebKit's
//! failed-navigation callbacks; `browser_fail_linux.rs`: WebKitGTK's `load-failed`; `browser_fail_win.rs`: WebView2's
//! `NavigationCompleted`) and hands the error here; the shape and the code tables are pure, so they are unit-tested
//! without a webview. The frontend reads one vocabulary: the `NSURLError` codes of macOS.

use serde_json::{Value, json};

/// The vocabulary's domain.
pub const URL_DOMAIN: &str = "NSURLErrorDomain";

/// The domain of an error status with an empty page; `code` is the status.
#[cfg(any(test, not(target_os = "macos")))]
pub const HTTP_DOMAIN: &str = "HTTP";

/// WebView2's `COREWEBVIEW2_WEB_ERROR_STATUS` and the response status as `(domain, code)`; `None` when there is
/// nothing to report (superseded navigation, a sign-in the webview is asking for).
#[cfg(any(test, windows))]
pub fn webview2_error(status: i32, http: i32) -> Option<(&'static str, i64)> {
    Some(match status {
        // OPERATION_CANCELED, VALID_AUTHENTICATION_CREDENTIALS_REQUIRED, VALID_PROXY_AUTHENTICATION_REQUIRED
        14 | 17 | 18 => return None,
        _ if http >= 400 => (HTTP_DOMAIN, http.into()),
        // the certificate statuses
        1..=5 => (URL_DOMAIN, -1200),
        // TIMEOUT
        7 => (URL_DOMAIN, -1001),
        // SERVER_UNREACHABLE, CONNECTION_ABORTED, CONNECTION_RESET, CANNOT_CONNECT
        6 | 9 | 10 | 12 => (URL_DOMAIN, -1004),
        // DISCONNECTED
        11 => (URL_DOMAIN, -1009),
        // HOST_NAME_NOT_RESOLVED
        13 => (URL_DOMAIN, -1003),
        other => ("WebView2", other.into()),
    })
}

/// `browser://<tab>` payload for a failed load of `url`. `domain`/`code` are the `NSError` ones, so the frontend
/// can tell a refused connection from a bad certificate; `message` is WebKit's own localized text. Mirrors
/// `LoadEvent` (`event: "fail"`) in `apps/desktop/src/lib/browserLoad.ts`.
pub fn payload(url: &str, code: i64, domain: &str, message: &str) -> Value {
    json!({"event": "fail", "url": url, "code": code, "domain": domain, "message": message})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_is_what_the_frontend_reads() {
        let p = payload(
            "http://localhost:1/",
            -1004,
            "NSURLErrorDomain",
            "Could not connect to the server.",
        );
        assert_eq!(p["event"], "fail");
        assert_eq!(p["url"], "http://localhost:1/");
        assert_eq!(p["code"], -1004);
        assert_eq!(p["domain"], "NSURLErrorDomain");
        assert_eq!(p["message"], "Could not connect to the server.");
    }

    #[test]
    fn webview2_statuses_read_as_the_kinds_the_page_knows() {
        assert_eq!(webview2_error(12, 0), Some((URL_DOMAIN, -1004)));
        assert_eq!(webview2_error(13, 0), Some((URL_DOMAIN, -1003)));
        assert_eq!(webview2_error(2, 0), Some((URL_DOMAIN, -1200)));
        assert_eq!(webview2_error(0, 500), Some((HTTP_DOMAIN, 500)));
        assert_eq!(webview2_error(14, 0), None);
        assert_eq!(webview2_error(17, 401), None);
    }

    #[test]
    fn quotes_in_a_message_stay_valid_json() {
        let p = payload("http://a/", -1, "D", "bad \"thing\"\n");
        let back: Value = serde_json::from_str(&p.to_string()).unwrap();
        assert_eq!(back["message"], "bad \"thing\"\n");
    }
}
