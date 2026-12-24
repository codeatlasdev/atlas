---
section: Added
areas: crew, desktop, mobile
---
**Crew: one conversation per issue, pull request or chat (`session: per_subject`).** A crewmate or a GitHub automation can now carry on the engine conversation of the latest task about the same issue or pull request (or the same Telegram chat), so the follow-up on issue 54 no longer lands in the conversation of issue 58; a subject with no earlier task starts a new one. Choose **One conversation per issue or chat** in the crewmate's Conversation setting and in the automation dialog (**One per issue** in Atlas Mobile); `crewmate_list` reports it. A server rolled back to an older version starts such tasks with a conversation of their own instead of stopping.
Try: Open a crewmate's settings, set Conversation to One conversation per issue or chat, then ask it about two different issues: each keeps its own conversation.
