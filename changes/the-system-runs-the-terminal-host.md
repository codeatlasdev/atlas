---
section: Fixed
areas: desktop, cli
---
**Force quitting Atlas no longer ends your terminals.** On macOS and on Linux with systemd the system now runs the terminal host, restarts it if it crashes, and a running one moves over without losing a terminal. What you allowed Atlas in Privacy & Security still applies to your terminals. On macOS 13 and later you see a notice that Atlas added a background item. `atlas doctor` says when the host is not run this way and how to fix it.
