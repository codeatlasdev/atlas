//! WebView2 side of `browser_fail`: `NavigationCompleted` with `IsSuccess` false is a failed load, also the empty
//! 4xx/5xx page (an error page the server sent stays: `browser_fail::webview2_error`). Registered after wry's own
//! handler, so the `fail` event follows its `load`.

use tauri::{AppHandle, Emitter};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2NavigationCompletedEventArgs2;
use webview2_com::{ExecuteScriptCompletedHandler, NavigationCompletedEventHandler, take_pwstr};
use windows::core::{PCWSTR, w};
use windows_core::{BOOL, Interface, PWSTR};

use crate::browser_fail::{HTTP_DOMAIN, payload, webview2_error};

/// Whether the document holds anything the server sent: WebView2's own error page (`chrome-error:`) does not count;
/// an element or text in the body does, an empty framework shell included.
const HAS_CONTENT: PCWSTR = w!(
    "location.protocol !== 'chrome-error:' && !!document.body && \
     (document.body.children.length > 0 || document.body.textContent.trim() !== '')"
);

/// Report failed loads of the child webview `v` (tab `tab`) as `browser://<tab>` `fail` events.
pub fn install(app: &AppHandle, v: &tauri::Webview, tab: String) {
    let app = app.clone();
    let _ = v.with_webview(move |pw| unsafe {
        let Ok(webview) = pw.controller().CoreWebView2() else {
            return;
        };
        let handler = NavigationCompletedEventHandler::create(Box::new(move |webview, args| {
            let (Some(webview), Some(args)) = (webview, args) else {
                return Ok(());
            };
            let mut success = BOOL::default();
            args.IsSuccess(&mut success)?;
            if success.as_bool() {
                return Ok(());
            }
            let mut status = Default::default();
            args.WebErrorStatus(&mut status)?;
            let status = status.0;
            let mut http = 0i32;
            if let Ok(args) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
                args.HttpStatusCode(&mut http)?;
            }
            let mut uri = PWSTR::null();
            webview.Source(&mut uri)?;
            let url = take_pwstr(uri);
            let app = app.clone();
            let channel = format!("browser://{tab}");
            let report = move |has_content: Option<bool>| {
                let Some((domain, code)) = webview2_error(status, http, has_content) else {
                    return;
                };
                let message = if domain == HTTP_DOMAIN {
                    format!("HTTP {code}")
                } else {
                    String::new()
                };
                let _ = app.emit(&channel, payload(&url, code, domain, &message));
            };
            // Only an error status or an unnamed failure depends on what the document holds.
            if http < 400 && status != 0 {
                report(None);
                return Ok(());
            }
            let answered = ExecuteScriptCompletedHandler::create(Box::new(move |ran, json| {
                report(match (ran, json.as_str()) {
                    (Ok(()), "true") => Some(true),
                    (Ok(()), "false") => Some(false),
                    _ => None,
                });
                Ok(())
            }));
            webview.ExecuteScript(HAS_CONTENT, &answered)?;
            Ok(())
        }));
        let mut token = 0i64;
        let _ = webview.add_NavigationCompleted(&handler, &mut token);
    });
}
