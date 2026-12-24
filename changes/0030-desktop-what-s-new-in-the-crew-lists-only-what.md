---
section: Added
areas: crew, desktop, contributors
---
**Desktop: What's new in the Crew lists only what is about the Crew, and its dot lights only for news.** The Crew footer item used to open the whole Atlas release notes and its dot followed the app version, so it lit for any desktop update (a new terminal font) and never for a crew server update. Every changelog entry now ends its first line with the areas it is about (`<!-- areas: crew, desktop -->`), and the item opens the sheet scoped to the Crew: the entries about the Crew in the versions after the last one you saw there, newest first, each skipped version included, and the entries from before the marker found by their "Crew:" prefix or a crewmate in the title. The dot shows when such a version exists, or when a crew server now runs a newer Atlas than when you last looked; opening the item clears it. With nothing new the sheet says "Nothing new in the Crew since X" and a button opens the notes of every area. `scripts/changelog-lint.ts` fails an `[Unreleased]` entry with no areas and names the line.
Try: Open the Crew footer menu and choose What's new in the Crew.
