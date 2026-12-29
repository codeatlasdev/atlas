---
section: Fixed
areas: runtime
---
**The terminal host takes care of itself.** Its log has a size limit and counts repeated lines instead of writing them again. A damaged state file is kept aside and the last good copy is used. A crew, chat, phone or language server part that fails is turned off while terminals keep working, and after three crashes in a minute only the terminals start and the rest comes back one by one, the chat first. `atlas runtime --check` and `atlas doctor` say how it ended the last time. A full disk keeps terminals and chats running, and the app says which part is off.
