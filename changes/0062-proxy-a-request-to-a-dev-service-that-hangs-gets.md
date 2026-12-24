---
section: Fixed
areas: cli
---
**Proxy: a request to a dev service that hangs gets an error page instead of waiting forever.** A service that took the connection and never answered, or whose port was bound but not listening yet, could hold the request far past the 30 s hold, or until the client gave up ([#1284](https://github.com/codeatlasdev/atlas/issues/1284)). Getting connected is now bounded by the 30 s hold (every connect, and the ask to start an on-request service), and a service that has the request and has not begun its answer within 10 minutes gets a `504 gateway_timeout` naming it and its state; a slow but alive one, such as a cold compile or a paused debugger, is not cut before that, and a response that streams, an event stream or a WebSocket never is.
