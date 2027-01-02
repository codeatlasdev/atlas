// How loud the narration is, moment by moment: a crewmate's mouth on a stage opens with it.

import { existsSync } from "node:fs";
import type { NarrationLine, VoiceSpec } from "../lib/types.ts";
import { hasAsset } from "../lib/assets.ts";
import { lineWav, voiceKey } from "./voice.ts";

/** Measures a second. */
export const RATE = 15;

/** One line: when it starts and how open the mouth is (0..1), `RATE` times a second. */
export interface Spoken {
	at: number;
	open: number[];
}

export async function speech(v: VoiceSpec): Promise<Spoken[]> {
	return Promise.all(v.lines.filter((l) => hasAsset(voiceKey(v, l))).map(async (l) => ({ at: l.at, open: await openness(v, l) })));
}

async function openness(v: VoiceSpec, l: NarrationLine): Promise<number[]> {
	const wav = await lineWav(v, l, { offline: true });
	if (!existsSync(wav)) return [];
	const p = Bun.spawn(["ffmpeg", "-v", "error", "-i", wav, "-ac", "1", "-ar", "15000", "-f", "s16le", "-"], { stdout: "pipe" });
	const pcm = new Int16Array(await new Response(p.stdout).arrayBuffer());
	const step = 15000 / RATE;
	const rms: number[] = [];
	for (let i = 0; i + step <= pcm.length; i += step) {
		let sum = 0;
		for (let j = i; j < i + step; j++) sum += pcm[j]! ** 2;
		rms.push(Math.sqrt(sum / step));
	}
	// Against the line's own loud syllables, so a whisper moves the mouth as a laugh does.
	const loud = [...rms].sort((a, b) => a - b)[Math.floor(rms.length * 0.92)] || 1;
	return rms.map((r) => +Math.min(1, r < loud * 0.08 ? 0 : (r / loud) ** 0.7).toFixed(2));
}
