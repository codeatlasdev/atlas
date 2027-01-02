# Site media

Made from code, never edited by hand. `manifest.json` lists every file with its hash: the site takes its versioned addresses from it, `scripts/fetch-media.ts` downloads what is not in git, and a deploy refuses a file that differs.

| Files | What | Made by |
|---|---|---|
| `app-<window>[-small]-<en\|pt-br>.webp` | the real app over a sample project, whole window (2200 px) and narrow window for phones (960 px) | `bun run site:shots --stills` |
| `tour.*`, `tour-pt-br.*` | the product film, 1920x1080, English and Portuguese: video (not in git), captions, chapters, poster, scrub pictures | `bun studio render tour`, `bun studio publish tour` |
| `demo.gif` | the terminal dashboard, shown in the repository README (not in git) | `demo/demo.tape` |

## The film

- **Picture:** the app's window and crewmates are the app's own components (`bun run site:shots`); everything else is drawn by `studio/src/scenes/stage.ts`.
- **Voice:** Lia, two voices designed for this film (ElevenLabs voice design, one per language), spoken by `eleven_v4`. It is synthetic: say so wherever that is required.
- **Music:** ElevenLabs Music (`music_v1`), generated for this film, used under the plan terms of the account that generated it.
- **Sound level:** the studio measures the delivered files and refuses them outside -14 LUFS ±0.7 or above a -1 dBFS peak.
