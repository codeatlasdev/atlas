---
section: Added
areas: crew, cli, security
---
**Invite someone to one project of your crew server.** `atlas crew invite <server> --project AC --role operator` gives a person that project and nothing else: they see its crewmates and tasks, and never learn that the server has another one. `atlas crew members <server> project <id> <project>` gives one more, changes the role or, with `--remove`, takes it away. Everyone who is already on your server keeps seeing all of it.
