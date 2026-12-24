---
section: Added
areas: crew
---
**Crew: the progress comment on GitHub speaks the project's language.** A crewmate's comment on an issue or PR ("Working on it.", "Done.", "Failed:", the pull request line) follows `language` of the repository's `.atlas/crew.yaml`: `pt-BR` gives "Trabalhando nisso.", "Concluído.", "Falhou:", and a project without the setting keeps English. What the agent wrote stays as written.
Try: Set `language: pt-BR` in a project's `.atlas/crew.yaml`, then give its crewmate an issue: the comment it posts on GitHub is in Portuguese.
