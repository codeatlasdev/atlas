---
section: Fixed
areas: cli, macos, linux
---
**After a crash of Atlas's host, a crewmate no longer has two agents on one task.** The agent of the interrupted turn is stopped before the task runs again, instead of going on in the same work tree until it next had something to print.
When the host cannot tell whether that agent is gone, the task is not run again and says which process to look at.
