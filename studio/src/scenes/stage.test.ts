import { describe, expect, test } from "bun:test";
import { ASPECTS, type Prop, type StageScene } from "../lib/types.ts";
import type { Spoken } from "../audio/speech.ts";
import { buildStage } from "./stage.ts";

const ctx = { aspect: ASPECTS["16:9"], fps: 30, asset: (p: string) => p, esc: (s: string) => s.replace(/</g, "&lt;") };
const build = (props: Prop[], voice: Spoken[] = []) => {
	const scene: StageScene = { id: "s", type: "stage", duration: 4, props };
	return buildStage(scene, ctx, { voice, take: async () => "take.mp4" });
};
const lia = (more: object = {}): Prop => ({ id: "lia", kind: "face", who: "lia", size: 300, x: 0, y: 0, ...more });

describe("a stage", () => {
	test("is the same film every time it is built", async () => {
		const voice = [{ at: 0.5, open: [0, 0.6, 1, 0.3, 0] }];
		expect(await build([lia({ talks: true })], voice)).toEqual(await build([lia({ talks: true })], voice));
	});
	test("a face that talks opens its mouth with the voice and shuts it when the line ends", async () => {
		const { js } = await build([lia({ talks: true })], [{ at: 1, open: [0, 0.8, 0.9] }]);
		expect(js).toMatch(/\.mouth",\{opacity:1\},1\.067/);
		expect(js).toMatch(/\.mouth",\{opacity:0\},1\.2/);
	});
	test("a face that does not talk keeps its mouth shut while somebody else speaks", async () => {
		const { js } = await build([lia()], [{ at: 1, open: [0, 0.8, 0.9] }]);
		expect(js).not.toContain(".mouth");
	});
	test("speech outside the scene moves nothing in it", async () => {
		const { js } = await build([lia({ talks: true })], [{ at: -3, open: [1, 1] }, { at: 9, open: [1, 1] }]);
		expect(js).not.toContain(".mouth");
	});
	test("two faces of one crewmate do not share the ids of their gradients", async () => {
		const { html } = await build([lia(), { ...lia(), id: "other" }]);
		const ids = [...html.matchAll(/ id="([^"]+)"/g)].map((m) => m[1]);
		expect(new Set(ids).size).toBe(ids.length);
	});
	test("the camera never shows what is outside the window, however near its edge it looks", async () => {
		const { js } = await build([{ id: "app", kind: "app", w: 1000, x: 0, y: 0, still: "x.webp", camera: [{ t: 0, x: 0.99, y: 0.01, zoom: 2 }] }]);
		expect(js).toContain('{x:-1000,y:0,scale:2}');
	});
	test("words are text, not markup", async () => {
		const { html } = await build([{ id: "w", kind: "words", text: "a <b> c", size: 20, x: 0, y: 0 }]);
		expect(html).not.toContain("<b>");
	});
});
