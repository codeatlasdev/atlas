// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, it } from "bun:test";
import { normalizeLook, resolvePaint, type CrewmateLook } from "../look.ts";
import { ROLE_KITS } from "../lookLabels.ts";
import { applyKit, COALESCE_MS, emptyHistory, record, redo, repaint, sameLook, undo } from "./lookEdit.ts";
import { fromHsl, harmonize, toHsl } from "./palette.ts";

const base: CrewmateLook = {
	color: "#22c55e",
	eyes: "happy",
	hat: "crown",
	tool: "wrench",
	outfit: "coat",
	face: "monocle",
};
const kit = (id: string) => ROLE_KITS.find((k) => k.id === id).kit;

describe("repaint", () => {
	it("keeps paint sparse: the field disappears once the last slot is cleared", () => {
		const one = repaint(base, "hat", "#ABCDEF");
		expect(one.paint).toEqual({ hat: "#abcdef" });
		const none = repaint(one, "hat", null);
		expect("paint" in none).toBe(false);
		expect(sameLook(none, base)).toBe(true);
	});

	it("does not touch the look it was given", () => {
		const before = structuredClone(base);
		repaint(base, "eyes", "#ff0000");
		expect(base).toEqual(before);
	});
});

describe("applyKit", () => {
	it("brings the kit's pieces in their own colours but keeps the eyes' and cheeks' colours", () => {
		const painted = {
			...base,
			paint: {
				hat: "#111111",
				hat_accent: "#222222",
				outfit: "#333333",
				tool_accent: "#444444",
				eyes: "#555555",
				cheeks: "#666666",
			},
		};
		const next = applyKit(painted, kit("captain"));
		expect(next).toMatchObject({ hat: "bicorne", tool: "compass", outfit: "coat", face: "none" });
		expect(next.paint).toEqual({ eyes: "#555555", cheeks: "#666666" });
		expect(resolvePaint(next).hat).toBe("#f1e4c2");
	});

	it("a duck kit changes the body colour and eyes, a job kit leaves them", () => {
		expect(applyKit(base, kit("straw-duck"))).toMatchObject({
			color: "#eab308",
			eyes: "dots",
			face: "duckbill-scar",
		});
		expect(applyKit(base, kit("fixer"))).toMatchObject({ color: base.color, eyes: base.eyes });
	});

	it("every kit over a painted look is still a look hostd accepts", () => {
		const painted = { ...base, paint: { hat: "#111111", eyes: "#555555" } };
		for (const k of ROLE_KITS) {
			const next = applyKit(painted, k.kit);
			expect(normalizeLook(next, "s")).toEqual(next);
		}
	});
});

describe("sameLook", () => {
	it("sees a painted slot, a repainted slot and a different order of the same paint", () => {
		expect(sameLook(base, repaint(base, "hat", "#123456"))).toBe(false);
		expect(sameLook(repaint(base, "hat", "#123456"), repaint(base, "hat", "#123457"))).toBe(false);
		const a = { ...base, paint: { hat: "#111111", eyes: "#222222" } };
		const b = { ...base, paint: { eyes: "#222222", hat: "#111111" } };
		expect(sameLook(a, b)).toBe(true);
	});
});

describe("history", () => {
	const step = (h, look, key, at) => record(h, look, key, at);

	it("undo then redo walks the same looks, and a new edit drops what was undone", () => {
		const a = base;
		const b = repaint(a, "hat", "#111111");
		const c = repaint(b, "tool", "#222222");
		let h = step(emptyHistory(), a, "x", 0);
		h = step(h, b, "y", 10_000);
		const u1 = undo(h, c);
		expect(u1.look).toBe(b);
		const u2 = undo(u1.history, u1.look);
		expect(u2.look).toBe(a);
		expect(undo(u2.history, u2.look)).toBeNull();
		const r1 = redo(u2.history, u2.look);
		expect(r1.look).toBe(b);
		expect(redo(redo(u2.history, u2.look).history, b).look).toBe(c);
		// An edit after undoing forgets the redo branch.
		expect(step(u1.history, u1.look, "z", 20_000).future).toEqual([]);
	});

	it("a burst of one kind of edit is one undo step, a pause or another kind starts a new one", () => {
		let h = emptyHistory();
		let look = base;
		for (let i = 0; i < 5; i++) {
			h = record(h, look, "paint:hat", i * 100);
			look = repaint(look, "hat", `#00000${i}`);
		}
		expect(h.past).toEqual([base]);
		h = record(h, look, "paint:hat", 4 * 100 + COALESCE_MS + 1);
		expect(h.past).toHaveLength(2);
		h = record(h, look, "paint:tool", 4 * 100 + COALESCE_MS + 2);
		expect(h.past).toHaveLength(3);
	});

	it("an edit with no key is never folded into the previous one", () => {
		let h = record(emptyHistory(), base, null, 0);
		h = record(h, base, null, 1);
		expect(h.past).toHaveLength(2);
	});
});

describe("harmonize", () => {
	const rands = [0, 0.13, 0.37, 0.5, 0.71, 0.99];
	const seeded = (seed) => {
		let s = seed;
		return () => (s = (s * 1664525 + 1013904223) >>> 0) / 2 ** 32;
	};

	it("paints only what is worn, every colour a #rrggbb, so the result survives normalizeLook", () => {
		const naked = { ...base, hat: "none", tool: "none", outfit: "none", face: "none" };
		for (let i = 0; i < 40; i++) {
			const paint = harmonize(naked, seeded(i));
			expect(Object.keys(paint).sort()).toEqual(["cheeks", "eyes"]);
			const dressed = harmonize(base, seeded(i));
			expect(Object.keys(dressed)).toHaveLength(10);
			const look = { ...base, paint: dressed };
			expect(normalizeLook(look, "s")).toEqual(look);
		}
	});

	it("keeps a main colour off the body and an accent readable against its main", () => {
		for (const color of ["#3d5bff", "#eab308", "#18181f", "#f4f5f8", "#22c55e"]) {
			for (let i = 0; i < 60; i++) {
				const look = { ...base, color, face: "none" };
				const p = harmonize(look, seeded(i * 7 + 1));
				for (const part of ["hat", "outfit"]) {
					const [, , bl] = toHsl(color);
					const [h, s, l] = toHsl(p[part]);
					const lost = s > 0.15 && Math.abs(h - toHsl(color)[0]) < 28 && Math.abs(l - bl) < 0.2;
					expect(lost, `${part} ${p[part]} on ${color}`).toBe(false);
					expect(Math.abs(toHsl(p[part])[2] - toHsl(p[`${part}_accent`])[2])).toBeGreaterThanOrEqual(0.19);
				}
			}
		}
	});

	it("never reads past the end of a list at the rand() boundaries", () => {
		for (const r of rands) {
			const paint = harmonize(base, () => r);
			for (const v of Object.values(paint)) expect(v).toMatch(/^#[0-9a-f]{6}$/);
		}
		expect(Object.values(harmonize(base, () => 1)).every((v) => /^#[0-9a-f]{6}$/.test(v))).toBe(true);
	});
});

describe("hsl", () => {
	it("round-trips the palette and wraps hues past 360 and below 0", () => {
		for (const hex of ["#3d5bff", "#eab308", "#18181f", "#f4f5f8", "#d6a84a"]) {
			const [h, s, l] = toHsl(hex);
			const back = fromHsl(h, s, l);
			const d = [1, 3, 5].map((i) =>
				Math.abs(Number.parseInt(back.slice(i, i + 2), 16) - Number.parseInt(hex.slice(i, i + 2), 16)),
			);
			expect(Math.max(...d)).toBeLessThanOrEqual(1);
		}
		expect(fromHsl(370, 1, 0.5)).toBe(fromHsl(10, 1, 0.5));
		expect(fromHsl(-60, 1, 0.5)).toBe(fromHsl(300, 1, 0.5));
	});
});
