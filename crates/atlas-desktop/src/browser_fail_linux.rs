//! WebKitGTK side of `browser_fail`: `load-failed` (and the TLS variant) say a navigation failed; a finished load
//! whose response is an error status with no body has nothing to show either.

use tauri::{AppHandle, Emitter};
use webkit2gtk::{
    NetworkError, PolicyError, URIResponseExt, WebResourceExt, WebViewExt, gio, glib,
};

use crate::browser_fail::{URL_DOMAIN, http_failure, payload};

/// Report failed loads of the child webview `v` (tab `tab`) as `browser://<tab>` `fail` events. The signals die
/// with the webview.
pub fn install(app: &AppHandle, v: &tauri::Webview, tab: String) {
    let app = app.clone();
    let _ = v.with_webview(move |pw| {
        let view = pw.inner();
        let report = move |url: &str, code: i64, domain: &str, message: &str| {
            let _ = app.emit(
                &format!("browser://{tab}"),
                payload(url, code, domain, message),
            );
        };
        let report = std::rc::Rc::new(report);
        let failed = report.clone();
        view.connect_load_failed(move |_, _, url, error| {
            if let Some((domain, code)) = classify(error) {
                failed(url, code, domain, error.message());
            }
            false
        });
        let untrusted = report.clone();
        view.connect_load_failed_with_tls_errors(move |_, url, _, _| {
            untrusted(url, -1200, URL_DOMAIN, "");
            false
        });
        view.connect_load_changed(move |view, event| {
            if event != webkit2gtk::LoadEvent::Finished {
                return;
            }
            let Some(resource) = view.main_resource() else {
                return;
            };
            let Some(response) = resource.response() else {
                return;
            };
            let status = response.status_code();
            if status < 400 {
                return;
            }
            let url = response.uri().map(|u| u.to_string()).unwrap_or_default();
            let report = report.clone();
            resource.data(gio::Cancellable::NONE, move |body| {
                let has_content = body.ok().map(|b| !b.is_empty());
                let status = i32::try_from(status).unwrap_or(i32::MAX);
                if let Some((domain, code)) = http_failure(status, has_content) {
                    report(&url, code, domain, &format!("HTTP {code}"));
                }
            });
        });
    });
}

/// A GLib load error in the page's vocabulary; `None` for a navigation that was only superseded or became a download.
fn classify(error: &glib::Error) -> Option<(&'static str, i64)> {
    if error.matches(NetworkError::Cancelled)
        || error.matches(PolicyError::FrameLoadInterruptedByPolicyChange)
    {
        return None;
    }
    let code = if error.matches(gio::IOErrorEnum::ConnectionRefused) {
        -1004
    } else if error.kind::<gio::ResolverError>().is_some() {
        -1003
    } else if error.kind::<gio::TlsError>().is_some() {
        -1200
    } else if error.matches(gio::IOErrorEnum::NetworkUnreachable) {
        -1009
    } else if error.matches(gio::IOErrorEnum::TimedOut) {
        -1001
    } else {
        return Some(("WebKitGTK", 0));
    };
    Some((URL_DOMAIN, code))
}
