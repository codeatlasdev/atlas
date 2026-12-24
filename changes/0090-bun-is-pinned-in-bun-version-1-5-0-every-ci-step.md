---
section: Fixed
areas: contributors
---
Bun is pinned in `.bun-version` (1.5.0): every CI step installs that version, `scripts/setup.sh` warns when your Bun differs, and the weekly toolchain report proposes a new Bun instead of adopting it. The desktop bundle budget no longer depends on which Bun is latest; it moved to 630.0 KiB because Bun 1.5.0 gzips the same bundle smaller, not because of code.
