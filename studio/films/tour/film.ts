// The product film of the website: a crewmate tells what changes for the person. Two cuts, one per language, from one
// function: same pictures, each with its own voice, app and timing. Times are seconds of the scene; the ones that wait
// for a word are `say(line) + the second of that word` (`words.ts`).

import type { Chapter, Cut, Film, NarrationLine, Prop, StageScene } from "../../src/lib/types.ts";
import { CUES, LINES, type Lang, VOICE } from "./words.ts";

const IRIS = 0.55;
const AGENTS = ["claude-code", "codex-black", "omp", "opencode"] as const;
const LABEL = { "claude-code": "Claude Code", "codex-black": "Codex", omp: "omp", opencode: "OpenCode" };

/** The mess: where each window lands, how it leans. */
const MESS: [x: number, y: number, w: number, h: number, turn: number, title: string][] = [
	[330, 250, 430, 270, -7, "api"],
	[820, 210, 400, 250, 4, "testes"],
	[1560, 260, 440, 280, 8, "main"],
	[280, 620, 400, 260, 6, "logs"],
	[1180, 300, 420, 260, -5, "web"],
	[1640, 640, 420, 270, -6, "fix-2"],
	[420, 890, 440, 260, -4, "docs"],
	[1480, 900, 430, 260, 5, "tmp"],
	[1000, 900, 420, 250, -3, "???"],
	[640, 470, 420, 260, 3, "app"],
	[1330, 560, 440, 270, 4, "checkout"],
	[960, 560, 480, 300, -2, "final_v3"],
];

/** How long the bed is asked to sneak, and the second its band really comes in (measured on the take). */
const SNEAK = 13;
const DROP = 18.5;

/** They pop up as she counts; the one that works and the one that waits step forward when she names them; then all fall. */
function windows(lang: Lang, mess: number, drop: number): Prop[] {
	const cue = CUES[lang];
	const t = (en: string, br: string) => (lang === "pt-br" ? br : en);
	return MESS.map(([x, y, w, h, turn, title], i): Prop => {
		const at = i < 3 ? 0.15 + i * 0.3 : 0.5 + cue.guess.twelve + (i - 3) * 0.11;
		const works = i === 9;
		const waits = i === 10;
		return {
			id: `w${i}`, kind: "window", x, y, w, h, turn, title: title === "testes" ? t("tests", "testes") : title,
			enter: { at, from: "pop" },
			leave: { at: drop + 0.15 + (i % 4) * 0.06, to: "below" },
			...(works ? { state: "working" as const, z: 30, moves: [{ t: mess + cue.mess.working - 0.2, x: 0, y: -20, scale: 1.25 }, { t: mess + cue.mess.waiting - 0.1, x: 0, y: 0 }] } : {}),
			...(waits ? { state: "waiting" as const, note: t("Can I? It's been 20 min", "Posso? Faz 20 min"), z: 31, shakes: mess + cue.mess.waiting + 0.5, moves: [{ t: mess + cue.mess.waiting - 0.1, x: -60, y: -20, scale: 1.4 }, { t: mess + cue.mess.rest - 0.2, x: 0, y: 0 }] } : {}),
		};
	});
}

/** The three under the name, as she asks the person in. */
function curtain(lang: Lang): Prop[] {
	const cue = CUES[lang];
	const t = (en: string, br: string) => (lang === "pt-br" ? br : en);
	return [
		{ id: "name", kind: "words", text: "Atlas", size: 330, x: 960, y: 260, enter: { at: 0.5, from: "below" } },
		{ id: "free", kind: "words", text: t("Free and open source", "De graça e de código aberto"), size: 84, x: 960, y: 480, enter: { at: 0.5 + cue.end.free, from: "below" } },
		{ id: "url", kind: "words", text: "atlas.codeatlas.com.br", size: 44, mono: true, x: 960, y: 590, enter: { at: 0.5 + cue.end.come - 0.3, from: "below" } },
		{ id: "rui", kind: "face", who: "rui", size: 400, x: 560, y: 850, enter: { at: 0.5 + cue.end.free + 0.3, from: "below" }, looks: [{ t: 2, x: 0.8, y: 0 }, { t: 4, x: 0, y: 0 }] },
		{ id: "nina", kind: "face", who: "nina", size: 400, x: 1360, y: 850, enter: { at: 0.5 + cue.end.free + 0.45, from: "below" }, looks: [{ t: 2.2, x: -0.8, y: 0 }, { t: 4, x: 0, y: 0 }] },
		{ id: "lia", kind: "face", who: "lia", size: 480, x: 960, y: 815, talks: true, enter: { at: 0.15, from: "below" } },
	];
}

function tour(lang: Lang): Cut {
	const pt = lang === "pt-br";
	const t = (en: string, br: string) => (pt ? br : en);
	const cue = CUES[lang];
	const scenes: StageScene[] = [];
	const lines: NarrationLine[] = [];
	const chapters: Chapter[] = [];
	let clock = 0;
	/** A scene whose lines start at `says`; it lasts `duration`. */
	function scene(id: string, ground: StageScene["ground"], duration: number, says: Record<string, number>, props: Prop[], iris?: [number, number], chapter?: string) {
		if (iris) clock -= IRIS;
		if (chapter) chapters.push({ t: +clock.toFixed(2), title: chapter });
		for (const [line, at] of Object.entries(says)) lines.push({ ...LINES[lang].find((l) => l.id === line)!, at: +(clock + at).toFixed(2) });
		scenes.push({ id, type: "stage", ground, duration: +duration.toFixed(2), props, fadeOut: 0, transitionIn: iris ? { type: "iris", duration: IRIS, x: iris[0], y: iris[1] } : { type: "cut", duration: 0 } });
		clock += duration;
	}

	const mess = 0.5 + cue.guess.end + 0.35;
	const drop = mess + cue.mess.luck;
	scene("mess", "blue", drop + 1.1, { guess: 0.5, mess }, [
		...windows(lang, mess, drop),
	], undefined, t("Twelve windows", "Doze janelas"));

	const fits = 0.35 + cue.hi.end + 0.3;
	scene("hi", "paper", fits + cue.fits.end + 0.9, { hi: 0.35, fits }, [
		{ id: "app", kind: "app", w: 1180, x: 1150, y: 640, still: `app-project-${lang}.webp`, enter: { at: 0.35 + cue.hi.live, from: "below" }, camera: [{ t: 0, x: 0.6, y: 0.2, zoom: 1.35 }] },
		...AGENTS.map((agent, i): Prop => ({ id: agent, kind: "logo", agent, label: LABEL[agent], x: [800, 1180, 1480, 1500][i]!, y: [330, 250, 330, 820][i]!, z: 20, enter: { at: fits + cue.fits.agents + i * 0.16, from: "above" }, leave: { at: fits + cue.fits.everyone - 0.1 + i * 0.05, to: "pop" } })),
		{ id: "rui", kind: "face", who: "rui", size: 300, x: 1020, y: 178, z: 3, enter: { at: fits + cue.fits.everyone, from: "pop" }, looks: [{ t: fits + cue.fits.everyone + 0.5, x: -0.9, y: 0.4 }] },
		{ id: "nina", kind: "face", who: "nina", size: 300, x: 1420, y: 178, z: 3, enter: { at: fits + cue.fits.everyone + 0.2, from: "pop" }, looks: [{ t: fits + cue.fits.everyone + 0.7, x: -0.9, y: 0.4 }] },
		{ id: "lia", kind: "face", who: "lia", size: 640, x: 960, y: 580, z: 10, talks: true, enter: { at: 0.05, from: "pop" }, looks: [{ t: 0.9, x: 0, y: 0 }, { t: 0.35 + cue.hi.live + 0.25, x: 0.9, y: 0.1 }, { t: fits, x: 0, y: 0 }, { t: fits + cue.fits.agents, x: 0.9, y: -0.5 }, { t: fits + cue.fits.everyone + 0.3, x: 0, y: 0 }], moves: [{ t: 0.35 + cue.hi.live - 0.15, x: -660, y: 150, scale: 0.8 }] },
	], [50, 50], t("Meet Lia", "Essa é a Lia"));

	const work = 0.4 + cue.ask.end + 0.3;
	const shown = work + cue.work.show;
	scene("ask", "blue", work + cue.work.end + 1.5, { ask: 0.4, work }, [
		{ id: "app", kind: "app", w: 1380, x: 1130, y: 540, enter: { at: 0, from: "right" }, take: { clip: `rec:window/ask-${lang}`, from: 0.4, start: 0.4, speed: 1.75 }, camera: [{ t: 0, x: 0.6, y: 0.46, zoom: 1.75 }, { t: 2.3, x: 0.604, y: 0.6, zoom: 1.5 }, { t: shown + 0.6, x: 0.604, y: 0.56, zoom: 1.6 }] },
		{ id: "lia", kind: "face", who: "lia", size: 430, x: 250, y: 740, talks: true, states: [{ t: 0, is: "idle" }, { t: work, is: "working" }, { t: shown, is: "idle" }], looks: [{ t: 0.3, x: 0.9, y: -0.3 }, { t: 0.4 + cue.ask.coffee - 0.5, x: 0, y: 0 }, { t: work, x: 0.8, y: 0.4 }, { t: shown + 0.2, x: 0, y: 0 }] },
		{ id: "cup", kind: "drawing", what: "coffee", size: 190, x: 300, y: 300, enter: { at: 0.4 + cue.ask.coffee - 0.3, from: "above" }, leave: { at: shown - 0.2, to: "above" } },
	], [50, 50], t("Ask your way", "Peça do seu jeito"));

	const yes = 0.45 + cue.serious.end + 0.35;
	const click = yes + cue.yes.yes + 0.1;
	scene("serious", "deep", yes + cue.yes.end + 1.2, { serious: 0.45, yes }, [
		{ id: "app", kind: "app", w: 1380, x: 800, y: 540, take: { clip: `rec:window/permission-${lang}`, start: click - 2.95 }, camera: [{ t: 0, x: 0.5, y: 0.5, zoom: 1 }, { t: 1.5, x: 0.6, y: 0.7, zoom: 1.65 }], pointer: [{ t: yes - 0.2, x: 0.62, y: 0.9 }, { t: click, x: 0.355, y: 0.708, click: true }] },
		{ id: "lia", kind: "face", who: "lia", size: 430, x: 1690, y: 740, talks: true, states: [{ t: 0, is: "asks" }, { t: click + 0.1, is: "idle" }], looks: [{ t: 0, x: 0, y: 0 }, { t: yes, x: -0.9, y: 0.1 }, { t: click + 0.4, x: 0, y: 0 }] },
	], [13, 68], t("You say yes", "Você diz sim"));

	const lid = 0.5 + cue.night.laptop + 0.25;
	const hop = 0.5 + cue.night.server - 0.45;
	scene("night", "ink", 0.5 + cue.night.end + 1.1, { night: 0.5 }, [
		{ id: "moon", kind: "drawing", what: "moon", size: 210, x: 1560, y: 230, enter: { at: lid + 0.2, from: "above" } },
		{ id: "laptop", kind: "drawing", what: "laptop", size: 700, x: 540, y: 700, acts: lid },
		{ id: "server", kind: "drawing", what: "server", size: 480, x: 1380, y: 800, enter: { at: lid + 0.3, from: "below" } },
		{ id: "lia", kind: "face", who: "lia", size: 400, x: 540, y: 330, talks: true, states: [{ t: 0, is: "idle" }, { t: hop + 1, is: "working" }], looks: [{ t: 0, x: 0, y: 0 }, { t: lid, x: 0, y: 1 }, { t: hop - 0.3, x: 1, y: 0.3 }, { t: hop + 0.8, x: 0, y: 0 }], moves: [{ t: lid + 0.1, x: 0, y: 190 }, { t: hop, x: 440, y: -40, turn: 14 }, { t: hop + 0.45, x: 840, y: 150 }] },
	], [88, 68], t("While you are away", "Enquanto você está fora"));

	scene("morning", "paper", 0.35 + cue.morning.end + 1, { morning: 0.35 }, [
		{ id: "sun", kind: "drawing", what: "sun", size: 330, x: 300, y: 250, enter: { at: 0.35 + cue.morning.done - 0.9, from: "below" }, z: 0 },
		{ id: "app", kind: "app", w: 1240, x: 1200, y: 540, still: `app-crew-${lang}.webp`, enter: { at: 0.2, from: "right" }, camera: [{ t: 0, x: 0.6, y: 0.33, zoom: 1.25 }, { t: 0.35 + cue.morning.done + 1, x: 0.604, y: 0.3, zoom: 1.62 }] },
		{ id: "lia", kind: "face", who: "lia", size: 470, x: 290, y: 760, talks: true, states: [{ t: 0, is: "asleep" }, { t: 0.35 + cue.morning.done - 0.9, is: "idle" }], looks: [{ t: 0.35 + cue.morning.done + 0.5, x: 0.9, y: -0.3 }, { t: 0.35 + cue.morning.end, x: 0, y: 0 }] },
	], [72, 48], t("By morning", "De manhã"));

	scene("end", "blue", 0.5 + cue.end.end + 1.6, { end: 0.5 }, curtain(lang), [15, 70], t("Come work with us", "Vem trabalhar com a gente"));

	return {
		aspect: "16:9",
		out: lang === "en" ? "tour" : `tour-${lang}`,
		scenes,
		voice: { id: VOICE[lang], tag: "", stability: 0.35, similarity: 0.8, model: "eleven_v4", lufs: -14, lines },
		chapters,
		captions: { vtt: true, burned: false },
		poster: +(scenes[0]!.duration - IRIS + 0.35 + cue.hi.live - 0.4).toFixed(2),
		// The band comes in when Lia does.
		musicFrom: +Math.max(0, DROP - (scenes[0]!.duration - IRIS)).toFixed(2),
	};
}

const film: Film = {
	id: "tour",
	title: "Atlas, told by Lia",
	fps: 30,
	crf: 23,
	loudness: { target: -14, tolerance: 0.7 },
	music: {
		bed: "music:tour",
		plan: {
			styles: ["instrumental", "playful Brazilian samba-rock", "small live band in a dry room", "nylon guitar with muted percussive strums", "upright bass", "pandeiro", "cuica", "cheeky muted trombone", "104 BPM", "human timing", "mischievous and warm"],
			never: ["vocals", "synths", "risers", "corporate pop", "ukulele", "whistling", "cinematic"],
			parts: [
				{ name: "Sneaking in", seconds: SNEAK, styles: ["solo plucked upright bass", "finger snaps", "very sparse", "lots of silence", "tiptoe"], never: ["drums", "guitar", "trombone", "pandeiro"] },
				{ name: "The band walks in", seconds: 22, styles: ["full band drops in on the first beat", "joyful groove", "handclaps", "trombone riff"] },
				{ name: "Late at night", seconds: 11, styles: ["quiet and intimate", "only upright bass and brushed nylon guitar", "soft"], never: ["trombone", "handclaps"] },
				{ name: "Morning", seconds: 18, styles: ["full band returns", "joyful groove", "handclaps", "clean final hit"] },
			],
		},
		bedLufs: -21,
		fadeIn: 0.4,
		fadeOut: 1.5,
		duck: { threshold: 0.03, ratio: 2.5, attack: 60, release: 450 },
		source: "ElevenLabs Music (music_v1), instrumental, generated for this film",
		license: "Generated music, used under the ElevenLabs plan terms of the account that generated it.",
	},
	cuts: [tour("en"), tour("pt-br")],
};

export default film;
