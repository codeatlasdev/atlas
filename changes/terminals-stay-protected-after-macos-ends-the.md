---
section: Fixed
areas: terminal, macos
---
**Terminals stay protected after macOS ends the login.** The process that keeps terminals alive through a crash of the host was taken for one of another app and started again, dozens of times a second, for as long as the host ran. One is now enough, and it holds the terminals.
