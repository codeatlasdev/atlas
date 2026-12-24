---
section: Fixed
areas: desktop, cli
---
**`atlas term send <pty> "" --enter` presses Enter and nothing else.** Sent to an agent tab it also sent an empty paste, which Claude Code reads as "paste the clipboard": a picture on your clipboard was attached to the message.
