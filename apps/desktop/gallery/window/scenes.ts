/** The windows the website shows, by name, and the takes of its film: what happens in them, one picture per step. */
import { scene, type Scene } from "../scene.ts";
import {
	allowed,
	ANSWER,
	ASKED,
	boot,
	done,
	ended,
	plan,
	prompt,
	push,
	running,
	say,
	setState,
	started,
	STEPS,
	told,
	waits,
	windowBackend,
	write,
} from "./story.ts";

const shown = (front: Parameters<typeof boot>[0], asked = true): Scene =>
	scene({
		component: () => import("./Window.svelte"),
		backend: windowBackend,
		setup: async () => {
			if (asked) told();
			waits();
			await boot(front);
			if (!asked) await setState("coupon", "idle");
		},
	});

export const WINDOWS: Record<string, () => Scene> = {
	chat: () => shown("coupon"),
	permission: () => shown("checkout"),
	project: () => shown("project"),
	crew: () => shown("crew"),
	/** The three crewmates on their own, in every state the page and the film draw them in. */
	faces: () => scene({ component: () => import("./Faces.svelte"), backend: {} }),
	/** The same chat before anything was asked. */
	ask: () => shown("coupon", false),
};

/** What is on each window once it is whole: its parts load when they first show. */
export const SEEN: Record<keyof typeof WINDOWS, string> = {
	chat: "bun test",
	permission: "git push",
	project: "docs/release-2.4",
	crew: "vite 9",
	ask: "feat/coupon",
	faces: "",
};

/** One thing that happens, and how long its picture stays (seconds). */
type Beat = [hold: number, act?: () => unknown];

/** The message box: it comes with the conversation, which the app reads first. */
async function field() {
	for (let tries = 0; tries < 200; tries++) {
		const box = document.querySelector<HTMLElement>(".content :is(textarea, [contenteditable=true])");
		if (box) return box;
		await new Promise((next) => setTimeout(next, 50));
	}
	throw new Error("the message box did not show");
}
async function type(text: string) {
	const box = await field();
	box.focus();
	document.execCommand("insertText", false, text);
}
const words = (text: string) => text.match(/\S+\s*/g) ?? [];

function asking(): Beat[] {
	const beats: Beat[] = [[0.7]];
	for (const word of words(ASKED)) beats.push([0.13, () => type(word)]);
	beats.push([0.5]);
	beats.push([
		0.4,
		async () => {
			const box = await field();
			box.focus();
			document.execCommand("selectAll");
			document.execCommand("delete");
			await setState("coupon", "working");
			await push("coupon", "m1", running, prompt("m1", ASKED));
		},
	]);
	beats.push([0.6, () => push("coupon", "m1", plan(0))]);
	STEPS.forEach(([id, tool, summary, end], i) => {
		beats.push([0.45, () => push("coupon", "m1", started(id, tool, summary))]);
		beats.push([
			0.25,
			async () => {
				await push("coupon", "m1", end ?? ended(id, tool));
				await push("coupon", "m1", plan([0, 1, 2, 3, 4][i]!));
			},
		]);
	});
	let at = 0;
	for (const word of words(ANSWER)) {
		const from = at;
		at += word.length;
		beats.push([0.05, () => write("coupon", "m1", "w1", word, from)]);
	}
	beats.push([
		2.5,
		async () => {
			await push("coupon", "m1", say("w1", ANSWER, true));
			await push("coupon", "m1", done);
			await setState("coupon", "done");
		},
	]);
	return beats;
}

const answering: Beat[] = [
	[3],
	[
		0.9,
		async () => {
			await allowed();
			await push("checkout", "k1", started("p", "Bash", "git push -u origin fix/checkout-504"));
			await setState("checkout", "working");
		},
	],
	[0.3, () => push("checkout", "k1", ended("p", "Bash"))],
	[
		2.5,
		async () => {
			await push("checkout", "k1", done);
			await setState("checkout", "done");
		},
	],
];

export const TAKES: Record<string, { window: string; beats: () => Beat[] }> = {
	ask: { window: "ask", beats: asking },
	permission: { window: "permission", beats: () => answering },
};
