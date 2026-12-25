---
section: Fixed
areas: site, contributors
---
**The site cannot lose its videos on a deploy.** `bun run site:deploy` refuses without every media file of the manifest and checks the live site afterwards; `bun scripts/fetch-media.ts` verifies each download and has a second source.
<!-- internal -->
