---
section: Fixed
areas: runtime, macos
---
**Stopping an agent stops everything it was starting.** On macOS a command that an agent, a language server or a terminal was starting at the very moment it was stopped could go on running without an owner. It is ended too now.
