# A loading indicator rests after a few seconds

[#815](https://github.com/codeatlasdev/atlas/issues/815): a chat tab whose agent has not said `ready` cost 16 % of a core on Linux (24 % in the first report) from its loading spinner; the same tab without it costs 0.3 %. Release build, private headless sway on the GPU, 30 s windows, [`docs/perf/loading-spinner-tools/`](https://github.com/codeatlasdev/atlas/tree/76c4ef610278815ff0c54143a44ef05271ef291c/docs/perf/loading-spinner-tools). Each window starts once the 1-minute load is under 2, 12 s after the tab opens, and reads CPU time per thread from `/proc/<pid>/task/*/schedstat` for every process of the instance.

## Cause

The spinner is the kit's `<Spinner>`: an SVG with `animation: ca-spin 0.8s linear infinite`, a rotate on a 24 px element. One running CSS animation keeps WebKitGTK's web process, UI process and compositor at 60 fps however small it is ([linux-webkit-study.md](linux-webkit-study.md)). Nothing else in the chat tab animates: `getAnimations()` listed that one animation, and injecting `.ca-spinner { animation: none }` into the live page brought the tab to the cost of a chat that said `ready`.

A stepped timing function does not help: with `steps(8)`, `steps(12)` or a 1.6 s period the animation still runs and the cost stays at its full value (29-31 %, measured at load 12, against 29.5 % unmodified) (the compositor is woken per animation tick, not per drawn change).

## What changed

Loading indicators turn for about 8 s and then stay as the still shape they are drawn as (`animation-iteration-count`, finite). The text beside the spinner ("Starting omp…") still says what is going on. `app.css` sets the count for the kit's spinner, skeleton and indeterminate bar (the kit declares them in an `@layer`, so an unlayered rule decides; the kit still owns the motion). The app's own loops that mean "in flight" got a finite count in their component: the service ring (`StatusRing`), the sidebar's warning dot (`.dot.warn`), the drawers' in-flight dot (`StatusDot`), the browser tab's load bar (`.native-load`), the LSP, PDF and rich-view spinners and the What's New download bar and skeleton. `prefers-reduced-motion` keeps its global rule.

Not changed: indicators of a crewmate working (typing dots, hats, the mic and read-aloud pulses) and the CSS blink of a focused caret. They are the product saying "this is alive", and the caret is #814.

## Numbers

Total CPU of the app, the web process and hostd, % of a core, 30 s windows alternated base / fix, each started at load < 2 (`load` is the 1-minute average at the start of the window).

| surface | main | this change | wakeups/s main → change |
|---|---|---|---|
| chat waiting for `ready`, composer focused | 16.2 / 16.0 / 16.1 % (load 1.82 / 1.86 / 1.45) | 1.45 / 1.44 / 1.46 % (1.40 / 1.68 / 1.34) | 977-1010 → 129-130 |
| chat waiting for `ready`, composer blurred | 15.6 / 15.7 % (1.86 / 1.56) | 0.32 / 0.30 % (2.03 / 2.03) | 897-941 → 22 |
| chat ready and idle (the resting tab), focused | 1.46 % (1.77) | 1.47 % (1.49) | 132 → 131 |
| chat ready and idle, blurred | - | 0.33 % (1.71) | 25 |
| service starting (Panel, ring + sidebar dot) | 30.5 / 31.0 / 30.9 % (1.82 / 4.06 / 1.39) | 3.06 / 2.99 / 2.59 % (1.93 / 1.99 / 1.45) | 1468-1588 → 119-251 |
| PR tab loading (a `gh` that never answers) | 15.7 / 15.6 / 15.7 % (1.69 / 2.90 / 1.75) | 0.33 / 0.26 / 0.25 % (2.13 / 1.36 / 2.57) | 892-919 → 19-37 |

Loads above 2 at the start of a window are in the table, not hidden: they were other agents starting work during the run (the gate checks only before the instance boots); the animation is the same 15.6 % at load 1.4 and at load 2.9.

A waiting chat now costs what a ready one costs: 0.3 % with nothing focused, 1.45 % with the composer focused (its caret blinks; that is the #814 finding about the composer, left as it is). The service row's remaining 2.6-3.1 % is the Panel's five charts redrawn per sample with a running stack ([linux-webkit-round2.md](linux-webkit-round2.md)), not an animation: `getAnimations()` is empty. Raw windows: [loading-spinner.jsonl](https://github.com/codeatlasdev/atlas/blob/76c4ef610278815ff0c54143a44ef05271ef291c/docs/perf/loading-spinner.jsonl).

Not measured on their own: diff loading and worktree creating (they show the same kit `<Spinner>` for less than a second; the state cannot be held) and the rest of the list above (the PR tab is the same spinner in another tab), which share the mechanism and are covered by `loadingMotion.test.ts`.

Side finding: a chat whose process never says `ready` is ended about 60 s after the tab opens ("Process ended"); the stand-in received `SIGTERM` at 61 s. The sender was not found. The windows start 12 s after the tab opens for that reason.

## Test

`src/lib/loadingMotion.test.ts` mounts the real kit components and the app's own, with their compiled CSS and the cascade as the browser resolves it (`test/motion.ts` `loops()`: the kit's layered rules rank below `app.css`), and requires every loading indicator to turn 2 to 15 s and then stop. It was red first for the spinner, skeleton, service ring (infinite) and green with the change; removing the `app.css` block fails the spinner and skeleton cases.
