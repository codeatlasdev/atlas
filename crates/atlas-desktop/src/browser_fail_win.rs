//! WebView2 side of `browser_fail`: `NavigationCompleted` with `IsSuccess` false is a failed load, also the empty
//! 4xx/5xx page. Registered after wry's own handler, so the `fail` event follows its `load`.

use tauri::{AppHandle, Emitter};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2NavigationCompletedEventArgs2;
use webview2_com::{NavigationCompletedEventHandler, take_pwstr};
use windows_core::{BOOL, Interface, PWSTR};

use crate::browser_fail::{HTTP_DOMAIN, payload, webview2_error};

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
            let mut http = 0i32;
            if let Ok(args) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
                args.HttpStatusCode(&mut http)?;
            }
            let Some((domain, code)) = webview2_error(status.0, http) else {
                return Ok(());
            };
            let mut uri = PWSTR::null();
            webview.Source(&mut uri)?;
            let message = if domain == HTTP_DOMAIN {
                format!("HTTP {code}")
            } else {
                String::new()
            };
            let _ = app.emit(
                &format!("browser://{tab}"),
                payload(&take_pwstr(uri), code, domain, &message),
            );
            Ok(())
        }));
        let mut token = 0i64;
        let _ = webview.add_NavigationCompleted(&handler, &mut token);
    });
}
