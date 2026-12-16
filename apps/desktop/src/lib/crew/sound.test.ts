// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { CrewSounds, chimeNotes, readSoundPref, shouldPlay } from "./sound.ts";

const done = { kind: "done", key: "task-1:done" };
const needs = { kind: "needs_you", key: "att-1" };

describe("shouldPlay", () => {
	test("Off never plays; All plays both; Only when needed plays just needs-you", () => {
		expect(shouldPlay("off", done, new Set())).toBe(false);
		expect(shouldPlay("off", needs, new Set())).toBe(false);
		expect(shouldPlay("all", done, new Set())).toBe(true);
		expect(shouldPlay("all", needs, new Set())).toBe(true);
		expect(shouldPlay("needs_you", done, new Set())).toBe(false);
		expect(shouldPlay("needs_you", needs, new Set())).toBe(true);
	});

	test("the same task or request never plays twice", () => {
		expect(shouldPlay("all", done, new Set([done.key]))).toBe(false);
		expect(shouldPlay("all", needs, new Set([needs.key]))).toBe(false);
	});

	test("silent while the window is on that crewmate's own chat, and for a request that was already old when read", () => {
		expect(shouldPlay("all", { ...done, watching: true }, new Set())).toBe(false);
		expect(shouldPlay("all", { ...needs, ageS: 600 }, new Set())).toBe(false);
		expect(shouldPlay("all", { ...needs, ageS: 2 }, new Set())).toBe(true);
	});
});

describe("readSoundPref", () => {
	test("off unless the person chose all or needs_you; a stray value is off", () => {
		const store = (v) => ({ getItem: () => v });
		expect(readSoundPref(store(null))).toBe("off");
		expect(readSoundPref(store("all"))).toBe("all");
		expect(readSoundPref(store("needs_you"))).toBe("needs_you");
		expect(readSoundPref(store("loud"))).toBe("off");
	});
});

describe("chimeNotes", () => {
	test("done is E5 then E6, 180 ms each after a 100 ms gap, gain 0.14", () => {
		const c = chimeNotes("done");
		expect(c.gain).toBe(0.14);
		expect(c.notes).toEqual([
			{ hz: 659, at: 0, ms: 180 },
			{ hz: 1318, at: 280, ms: 180 },
		]);
		expect(c.fadeInMs).toBe(10);
		expect(c.fadeOutMs).toBe(50);
	});

	test("needs-you is A5 then E5, 150 ms each after a 120 ms gap, gain 0.12", () => {
		const c = chimeNotes("needs_you");
		expect(c.gain).toBe(0.12);
		expect(c.notes).toEqual([
			{ hz: 880, at: 0, ms: 150 },
			{ hz: 659, at: 270, ms: 150 },
		]);
	});
});

describe("CrewSounds", () => {
	function rig(pref) {
		const played = [];
		const s = new CrewSounds({ play: (k) => played.push(k) }, pref);
		return { s, played };
	}

	test("plays once per event key", () => {
		const { s, played } = rig("all");
		s.announce(done);
		s.announce(done);
		s.announce(needs);
		expect(played).toEqual(["done", "needs_you"]);
	});

	test("an event heard while Off does not chime when the person turns sound on later", () => {
		const { s, played } = rig("off");
		s.announce(needs);
		s.pref = "all";
		s.announce(needs);
		expect(played).toEqual([]);
	});

	test("remember() marks a request seen without a chime", () => {
		const { s, played } = rig("all");
		s.remember([needs.key]);
		s.announce(needs);
		expect(played).toEqual([]);
	});
});
