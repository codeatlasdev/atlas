---
section: Added
areas: crew, desktop, site, contributors
---
**Crew: What's new in the Crew has a try-this for every headline, in the app and on the site.** The Crew footer item opens a page of the Crew's headlines in the versions since the one you last saw (a skipped version lists both, newest first), each with one thing to do (**Try this**) and, where a screen exists, **Show me**, a deep link that opens it; the dot lights once per update and clears when you open the page. The page is built at release from the Crew headlines of `CHANGELOG.md` that carry a `Try:` line under them (`<!-- show: id -->` ends it when there is a screen to open, `<!-- internal -->` says there is nothing to try), is bundled in the app so it works offline, reads in English or pt-BR, and is on the site at `/changelog/crew/`. `bun run release` and the release workflow run `bun scripts/crew-news.ts check <version>`, which fails a release whose Added or Changed Crew line has neither and names the line.
Try: Open the Crew footer menu, choose What's new in the Crew and press Show me on a headline. <!-- show: server-settings -->
