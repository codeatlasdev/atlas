// `bun studio music <film>`: the film's music bed, made from the plan in its `music` and cached under its asset key.

import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { assetPath, hasAsset, registerAsset } from "../lib/assets.ts";
import { CACHE, secret, StudioError } from "../lib/paths.ts";
import type { Film } from "../lib/types.ts";

export async function filmMusic(film: Film, force = false): Promise<string> {
	const music = film.music;
	if (!music?.plan) throw new StudioError(`${film.id} has no music plan`, "set music.plan in its film.ts");
	if (hasAsset(music.bed) && !force) return assetPath(music.bed);
	const res = await fetch("https://api.elevenlabs.io/v1/music?output_format=mp3_44100_192", {
		method: "POST",
		headers: { "Content-Type": "application/json", "xi-api-key": secret("ELEVENLABS_API_KEY") },
		body: JSON.stringify({
			model_id: "music_v1",
			respect_sections_durations: true,
			composition_plan: {
				positive_global_styles: music.plan.styles,
				negative_global_styles: music.plan.never,
				sections: music.plan.parts.map((p) => ({ section_name: p.name, duration_ms: p.seconds * 1000, positive_local_styles: p.styles, negative_local_styles: p.never ?? [], lines: [] })),
			},
		}),
	});
	if (!res.ok) throw new StudioError(`ElevenLabs ${res.status} for the music of ${film.id}`, (await res.text()).slice(0, 300));
	const dir = join(CACHE, "music");
	mkdirSync(dir, { recursive: true });
	const file = join(dir, `${music.bed.slice("music:".length)}.mp3`);
	await Bun.write(file, await res.arrayBuffer());
	await registerAsset(music.bed, "music", file, `bun studio music ${film.id}`, { plan: music.plan });
	return file;
}
