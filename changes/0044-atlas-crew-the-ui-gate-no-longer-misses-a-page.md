---
section: Fixed
areas: crew
---
**Atlas Crew: the UI gate no longer misses a page that jumps in WebKit.** The layout shift caused by the last image to load was read before the browser had noted it, so now and then a page that jumps passed the `cls` check. The gate now waits for the next two frames before it reads.
