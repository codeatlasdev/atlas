---
section: Fixed
areas: crew, cli
---
**`atlas crew members` and `atlas crew invites` run against a real server.** `atlas hostd --crew-call` refused `member_*`, `invite_*` and `crew_telegram_link`, so these commands failed with "not allowed" on a real server; the allowlist now includes them (and `crew_presence`), and a test checks every command the people commands send against it.
