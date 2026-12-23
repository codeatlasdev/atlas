---
section: Added
areas: crew, desktop, mobile
---
**Crew: see whether a result reached you, why a scheduled run failed, and what a refused tool needs.** Each task says per channel whether the message was sent, held or not delivered and why; a failed run carries a coded cause and where it stopped, in the notice and on the task; a tool refused three times tells the agent to stop and asks you once for what would unblock it. `deliveries`, `ended_because` and `needs` are on the task for agents. `atlas crew task unblock|notify` answers from a terminal (`--json`), for the owner only.
Try: Block the Telegram bot, run a task, and read the line under its result in the Crew chat.
