---
section: Fixed
areas: runtime, cli
---
**Proxy: `idle_stop` no longer stops a service in the middle of a request.** A request counted as use only once it was answered, so a call or a stream longer than `idle_stop` could lose its service halfway. It now counts from the request to the last byte of the answer.
