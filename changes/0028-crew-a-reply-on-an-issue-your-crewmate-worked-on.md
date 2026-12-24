---
section: Added
areas: crew, desktop, mobile
---
**Crew: a reply on an issue your crewmate worked on starts a task, with no mention.** The GitHub event `issue_comment` starts a task when someone comments on an issue or PR that has a task of this crewmate (running, waiting, or ended within a window the automation sets, 7 days by default), or that passes the automation's filters; the commenter must pass `authors`, and the crew's own comments never count. By webhook and by poll; the task carries the comment and the issue, and on a PR it works on the PR's branch. Both editors offer the event and its window.
Try: Add an automation to a crewmate with the GitHub event New comment, then comment on an issue the crewmate worked on: it starts a task by itself.
