---
section: Added
areas: crew, desktop, mobile
---
**Crew: several Claude and Codex accounts on one crew server, chosen per crewmate, with failover.** Add a second subscription or an API key (Desktop server settings, the phone, or `atlas crew login <target> <agent> --account "Work Claude"`), give each crewmate the accounts it may use, and when a plan is used up it moves to the next account without repeating a tool call; with every account at its limit the task waits on a card with the earliest return instead of failing. The task names the account that carried it, every move is audited, and an API key never leaves hostd or reaches a log.
Try: Open the settings of a crew server, choose Agents and models, and press Add account under Claude Code.
