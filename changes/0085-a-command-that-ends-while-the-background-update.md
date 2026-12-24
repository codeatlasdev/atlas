---
section: Fixed
areas: cli
---
**A command that ends while the background update check is saving its result no longer leaves a stray `.update_check.tmp-…` file in `~/.atlas`.** The cache itself was always whole (written to a temp file and renamed), but a command that returned between the two left the temp file behind for good, and they piled up. Every command now removes the temp files of writers that are no longer running before it starts its check; the temp file of one still running is never touched.
