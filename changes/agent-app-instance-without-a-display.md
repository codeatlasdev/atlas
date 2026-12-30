---
section: Fixed
areas: desktop, macos
---
**An app instance for an agent no longer makes a display of its own.** `atlas app --agent` put its window on a virtual display. Starting or ending one at the wrong moment could take the macOS window server, and your login, with it, and none could start while the Mac was locked. Its window now stands outside every display, still never on your screen.
