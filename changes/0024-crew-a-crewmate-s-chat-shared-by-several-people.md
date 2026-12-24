---
section: Added
areas: crew, desktop, mobile
---
**Crew: a crewmate's chat shared by several people shows who wrote each message, who answered each card and from where, and who is looking.** On a server with members, every message and card names its author ("Asked by Luan", "Allowed by Matheus · phone"), the header shows who else has the chat open and when someone is typing (through hostd, within 2 seconds, gone when they leave), and **Needs you** has a **Mine / Everyone** filter. A person outside the crew through an app reads as "Eduardo (via Koatla)": the record is `author: {kind, id, name, via?}` (docs/crew.md). A server with one person reads exactly as before.
Try: Open a crewmate's chat on a server with two people, and let the other person send a message: it says who asked, and **Needs you** has a Mine / Everyone filter.
