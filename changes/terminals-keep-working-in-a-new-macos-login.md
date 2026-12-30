---
section: Fixed
areas: terminal, desktop, macos
---
**Terminals keep working when macOS opens a new login by itself.** When the window server is killed, macOS opens a new login, and it looks like a locked screen. The terminal host and all its terminals stayed in the old one, where nothing can open a window, use SSH or sign a commit. The host now moves into the new login with every terminal open. An idle shell opens again in the same folder. A program or an agent goes on, its pane has a button that opens it again, and `atlas term run -- <command>` runs what it cannot do from there.
