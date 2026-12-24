---
section: Fixed
areas: desktop
---
**CI and repo tests no longer fail on state they did not make.** Desktop tests ignore timers, calls and toasts another file left behind, two flicker-sweep runs use their own directories, the Linux idle gate measures an invalid scenario (and a cold start over budget) once more, and the pager restyle probe skips a missing `CHROME` and uses the headless shell.
