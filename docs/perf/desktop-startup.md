# Desktop start (#1529)

## What the page loads before the first screen

Gzip bytes of the startup closure, from `bun scripts/bundle-budget.ts` on the maintainer's Mac (the same command builds and measures):

| | before | after |
|---|---|---|
| JavaScript | 638546 B (157 chunks) | 338071 B (149 chunks) |
| CSS | 57967 B | 54926 B |

`apps/desktop/bundle-budget.json` holds the new level. What left the first load: the file icon set (1.3 MB of SVG, 41% of the startup module source), the Source control panel, the first-run globe and the recording tools.

## Start times

`scripts/linux-startup-bench.ts --idle-cpu 0 <atlas-desktop>` (about a minute, five starts) reports, cold and warm with p50/p95/max: window mapped, `app_ready`, first useful screen (`js:screen:useful`), ready for input (`js:input:ready`), and, in the warm starts, switching project, opening Settings and opening the Crew (first opening apart from the later ones).

The "Desktop opens (Linux, launch)" CI job runs it on a debug build and writes the numbers to its step summary and to the report artifact. Compare before and after only between runs of that job.

Not measured: macOS and Windows. No start time of the real app was taken on the maintainer's machine, so the effect of the smaller bundle on time is not yet known.
