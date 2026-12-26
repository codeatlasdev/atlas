---
section: Fixed
areas: crew
---
**A task that arrived while the crew server was starting could run twice.** A message, a schedule or a click that came in during a restart could make a task that the server then took for an interrupted one and ran again, in a new conversation. New tasks now wait in the queue until the server has recovered the ones it was running.
