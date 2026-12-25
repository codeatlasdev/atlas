//! Failed navigations of a browser tab, as the `browser://<tab>` event the frontend's `browserLoad.ts` reads.
//!
//! wry reports `Started`/`Finished` only, so a refused connection, an unknown host, a bad certificate or an empty
//! error response would leave the tab blank. Each system's own signal is hooked (`browser_fail_mac.rs`: WebKit's
//! failed-navigation callbacks; `browser_fail_linux.rs`: WebKitGTK's `load-failed`; `browser_fail_win.rs`: WebView2's
//! `NavigationCompleted`) and hands the error here; the shape and the code tables are pure, so they are unit-tested
//! without a webview. The frontend reads one vocabulary: the `NSURLError` codes of macOS.

use serde_json::{Value, json};

/// The vocabulary's domain.
#[cfg(any(test, not(target_os = "macos")))]
pub const URL_DOMAIN: &str = "NSURLErrorDomain";

/// The domain of an error status with an empty page; `code` is the status.
#[cfg(any(test, not(target_os = "macos")))]
pub const HTTP_DOMAIN: &str = "HTTP";

/// An error status is a failure only when the server sent nothing to show: its own 404 or 500 page (a dev server's
/// stack trace, a framework's empty `<div id="root">`) stays. `has_content` is `None` when the page could not be read,
/// which reports nothing.
#[cfg(any(test, not(target_os = "macos")))]
pub fn http_failure(status: i32, has_content: Option<bool>) -> Option<(&'static str, i64)> {
    (status >= 400 && has_content == Some(false)).then_some((HTTP_DOMAIN, status.into()))
}

/// WebView2's `COREWEBVIEW2_WEB_ERROR_STATUS`, the response status (0 when unknown) and whether the document has
/// anything from the server, as `(domain, code)`; `None` when there is nothing to report. WebView2's `IsSuccess` is
/// false for every 4xx and 5xx, page or not, so those (and an `UNKNOWN` status without a response status) are
/// judged by the content.
#[cfg(any(test, windows))]
pub fn webview2_error(
    status: i32,
    http: i32,
    has_content: Option<bool>,
) -> Option<(&'static str, i64)> {
    Some(match status {
        // OPERATION_CANCELED, VALID_AUTHENTICATION_CREDENTIALS_REQUIRED, VALID_PROXY_AUTHENTICATION_REQUIRED
        14 | 17 | 18 => return None,
        _ if http >= 400 => return http_failure(http, has_content),
        // UNKNOWN
        0 if has_content != Some(false) => return None,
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
        // A network error is one whatever the webview's own error page holds.
        assert_eq!(webview2_error(12, 0, Some(true)), Some((URL_DOMAIN, -1004)));
        assert_eq!(webview2_error(13, 0, None), Some((URL_DOMAIN, -1003)));
        assert_eq!(webview2_error(2, 0, None), Some((URL_DOMAIN, -1200)));
        assert_eq!(webview2_error(14, 0, Some(false)), None);
        assert_eq!(webview2_error(17, 401, Some(false)), None);
    }

    /// `IsSuccess` is false for any 4xx: a server's own error page must stay on screen.
    #[test]
    fn an_error_status_is_a_failure_only_with_nothing_to_show() {
        for http in [404, 500] {
            assert_eq!(
                webview2_error(0, http, Some(true)),
                None,
                "{http} with a page"
            );
            assert_eq!(
                webview2_error(0, http, Some(false)),
                Some((HTTP_DOMAIN, http.into())),
                "{http} empty"
            );
            assert_eq!(webview2_error(0, http, None), None, "{http} unreadable");
        }
        // No ICoreWebView2NavigationCompletedEventArgs2: no status either.
        assert_eq!(webview2_error(0, 0, Some(true)), None);
        assert_eq!(webview2_error(0, 0, None), None);
        assert_eq!(webview2_error(0, 0, Some(false)), Some(("WebView2", 0)));
    }

    #[test]
    fn quotes_in_a_message_stay_valid_json() {
        let p = payload("http://a/", -1, "D", "bad \"thing\"\n");
        let back: Value = serde_json::from_str(&p.to_string()).unwrap();
        assert_eq!(back["message"], "bad \"thing\"\n");
    }
}
