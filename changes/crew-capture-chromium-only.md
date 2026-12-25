---
section: Changed
areas: crew
---
**Crew: `capture` and the UI gate look in Chromium only.** **What you lose:** defects that only Safari or WebKit shows (iOS Safari, the WKWebView and WebKitGTK of a Tauri app) are no longer caught. Why: WebKit came from Playwright, and nothing else that runs on a Linux server gives the same screenshot (full page, dark theme, checks from before the page loads). A saved regression or a call that names `webkit` still works and says it was left out. The server now needs one pinned Chromium (about 130 MB to download) and no npm package: `atlas crew update` moves a server that has the capture browsers, or run `atlas crew browsers install`. The update keeps the runtime it replaced, and `atlas crew update --rollback` restores it. Steps take CSS selectors only (`text=` and `:has-text()` are refused).
Try: Ask a crewmate to capture a page of your app, then open the pictures on its task.
