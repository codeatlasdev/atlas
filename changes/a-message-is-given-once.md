---
section: Fixed
areas: desktop, cli
---
**A message is given to the agent once, also when Atlas stops at that very moment.** If Atlas's background process ended while a short turn was finishing, the next one could take the message for one never sent and give it to the agent again.
