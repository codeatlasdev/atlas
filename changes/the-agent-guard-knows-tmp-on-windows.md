---
section: Fixed
areas: cli, windows
---
**The agent guard knows `/tmp` on Windows.** In Git Bash it refused to delete scratch files under `/tmp` when part of the name came from a loop or from `xargs`, as if they could be somebody's checkout.
