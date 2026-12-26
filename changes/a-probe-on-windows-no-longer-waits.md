---
section: Fixed
areas: cli, runtime
---
**On Windows a service is seen as up as soon as its port answers.** Every check also waited for the second local address, which Windows takes about two seconds to refuse, so a service with a short `start_timeout` could be marked as failed while it was serving.
