---
section: Fixed
areas: crew, desktop, mobile, cli
---
**Crew: a crew server that is updating says Updating, not Can't reach.** hostd announces the restart (`atlas crew update`, a live upgrade) to Desktop, the phone and Telegram; a message sent meanwhile waits and goes when the server is back, and after 2 minutes without an answer it is shown as out of reach ([#1245](https://github.com/codeatlasdev/atlas/issues/1245)).
Try: Run `atlas crew update` on your server with its chat open: it says Updating, and a message you send then runs when it is back.
