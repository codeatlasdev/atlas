---
section: Fixed
areas: desktop, cli
---
**Your terminals survive a crash of the terminal host.** On macOS and Linux a small keeper holds them, so `kill -9` or a crash of hostd ends no program: it comes back with the same terminals, output and exit codes. Windows behaves as before.
