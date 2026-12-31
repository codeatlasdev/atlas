---
section: Added
areas: desktop, cli
---
**Point at anything with @.** In a project chat `@` now opens with everything there is, in sections: the changes that are not committed, files, the other conversations of the project (of any agent, in Atlas or in a terminal), the logs of its services and the MCP servers of the agent, each with how it stands: on, starting, waiting for a sign-in or failed, and why. `@changes` tells the agent what to look at, a conversation hands it what was said there, and a server says which tools to use. It works the same in every engine and from `atlas chat send`; `atlas chat sessions --json` gives the `mark` of each conversation and `atlas chat commands` lists the servers.
