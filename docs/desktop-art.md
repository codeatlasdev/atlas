---
title: "Desktop illustrations"
description: "The one language of Atlas Desktop's pictures: the world, the parts, the three sizes, what moves, and what never gets a picture."
---

# Desktop illustrations

A picture tells a state: a person knows where they are with the words covered. It never pushes work out of the way, and two different situations never share a drawing.

## The world

Atlas is a chart of your work: globe, map, route, harbour, ship, light and crew. The first run has the sea at night or in the morning, the Crew introduction has the ship. State pictures are the chart's small notes: **the thing itself** (a folder, a server, a crewmate, a bell), standing on the sea, with a dashed route when something is on its way or was expected from somewhere.

| Part | Means |
|---|---|
| sea (two waves) | the ground of every scene |
| dashed route | something comes from, or goes to, somewhere else |
| quay | a place where something could dock: nobody or nothing is there yet |
| dashed outline | the thing is not there |
| badge, bottom right | how it ends: `+` add it, check done, `?` unknown or lost, `!` broken, cross failed |
| crewmate head | the agents and the crew |

## Two levels

The line drawings below are for small places: panels, cards, rows. A state that owns a whole screen (`size="lg"`) may have a **scene** instead (`art/big/`): 340 x 230, filled shapes, sky, land and three planes of water (`Stage.svelte`), one light, the crew (`Mate.svelte`) and the ship where they belong. The scene answers the state by itself, with no badge: an empty berth for no agent, the ship cut off from its port by fog for an unreachable server. There are scenes for no project, no agents, a missing folder, a broken configuration, no crew server, a server that does not answer, nothing needing you, and an update done or failed; every other `lg` state draws its line stage. A scene grows with the window, 220 to 350px high, and by daylight (a light theme) it has a pale light and no stars. Scene colours are mixed from theme tokens; only the white of sails and eyes and the warmth of a flame are fixed.

## Line, shape, colour

- Line art, 1.75px that does not scale with the drawing, round caps and joins. Shapes are simple and closed; a subject fits a 64 x 64 box inside a 160 x 112 stage.
- Colours are theme tokens only (`--ca-text-secondary`, `--ca-surface-raised`, `--ca-brand-main`, `--ca-semantic-*`), so light, dark and imported editor themes work with no file of their own.
- One state colour per scene: accent to start something, green done, amber unknown, red failed. Colour never says it alone: the badge symbol does too.

## Three sizes

| `size` | Where | Draws |
|---|---|---|
| `lg` | a whole screen | the stage, up to 248px |
| `md` (default) | a pane or a popover | the stage, up to 184px |
| `sm` | a row, a card, a settings line | the 56px mark: the subject alone |

A place narrower than 280px draws the mark by itself (a container query), so a 260px side panel never holds a squeezed scene. The mark is a different drawing, not the large one scaled down.

## Movement

One arrival when the state appears (360ms for a line drawing, 520ms for a whole-screen scene), then still. Nothing loops (a looping picture costs CPU on an idle screen, `docs/perf/linux-webkit-study.md`), and reduced motion shows the final frame. The drawings are fetched on first use.

## Using it

```svelte
<EmptyState title={…} description={…}>
	{#snippet art()}<Art scene="folder-missing" size="lg" />{/snippet}
	{#snippet actions()}<Button>…</Button>{/snippet}
</EmptyState>
```

`Art` is `apps/desktop/src/lib/art/Art.svelte`; scenes are in `scenes.ts`, the shared pieces in `parts.ts`. A new scene needs a subject of its own (`scenes.test.ts` fails on a twin). A list that is empty and needs no button uses `ArtNote`. A state that is not an `EmptyState` puts `Art` where its large icon would go; in a row, inside a box 56px wide.

To add one: reuse a scene when the situation is the same one; otherwise add an entry to `scenes.ts` (its tone, its subject, its world) from the pieces in `parts.ts`. A whole-screen scene is also a component in `art/big/`, listed in `Art.svelte` (`WHOLE`) and `ArtFill.svelte`.

The rule `empty-state-art` (`scripts/rules/run.ts`, run by `bun run rules`) reports a new `EmptyState` with no `art` in `apps/desktop/src`; when it should have none, say why right above it: `<!-- art: none, <why> -->`. It reads `EmptyState` only: a state built by hand is not checked.

## Never drawn

Generic blobs, stock people, glow that means nothing, an emoji as decoration, a picture on a loading spinner.

**No picture on screens full of work**: terminal, editor, diff, log lines, board cards, lists with rows. There the visuals are the data: faces, bars, routes, state colours.
