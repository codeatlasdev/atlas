---
section: Fixed
areas: desktop, macos, linux, cli
---
**The downloaded app works on its own.** The macOS `.dmg`, the AppImage, the `.deb` and the `.rpm` carry the `atlas` command of the same build. When none is installed the app puts it in `~/.atlas/bin` and starts the terminal host with it, instead of asking you to run an install line; Atlas offers to add it to your terminal's `PATH`. A newer `atlas` already on the machine is never replaced.
