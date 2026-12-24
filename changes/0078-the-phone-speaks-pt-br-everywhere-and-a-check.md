---
section: Fixed
areas: mobile
---
**The phone speaks pt-BR everywhere, and a check keeps it so.** About 900 texts of Atlas Mobile (Crew settings, the permission dialogs, the problem view, the agents hub, the Crew list, git, terminal, pairing) were hardcoded English on a Portuguese phone; they now come from the catalog, and the day above a chat message follows the phone's date format ("Hoje, 12 de novembro"). `bun run i18n:check` fails on a new text literal under `apps/mobile/lib`. The Crew tab's Working group and Needs you chip, the crewmate profile header (it scrolled under the status bar), its Permission mode row, the tab titles and the permission rows of Settings no longer overflow or break words at the largest text size.
