---
section: Fixed
areas: desktop
---
**Reopening a terminal no longer types into it.** When the app started again, or the terminal host came back, a terminal read its history as new output: codes like `^[[?6c` were typed into the running program, and old copies, bells and notifications happened again. The history is now only drawn.
