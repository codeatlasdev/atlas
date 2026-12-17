// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, it } from "bun:test";
import { m } from "#lib/i18n/m.ts";
import { inLocale } from "../../../test/locale.ts";
import {
	CREWMATE_COLORS,
	defaultLook,
	FACES,
	isPainted,
	normalizeLook,
	PIECE_PAINT,
	randomLook,
	resolvePaint,
	shade,
	withPaint,
} from "./look.ts";
import { HAT_LABELS, ROLE_KITS } from "./lookLabels.ts";

describe("normalizeLook", () => {
	it("keeps each valid field and replaces only the invalid ones", () => {
		const d = defaultLook("crewmate-1");
		expect(normalizeLook({ color: "#ABCDEF", eyes: "lasers", hat: "crown" }, "crewmate-1")).toMatchObject({
			color: "#abcdef",
			eyes: d.eyes,
			hat: "crown",
		});
		expect(normalizeLook({ color: "red", eyes: "visor", hat: 7 }, "crewmate-1")).toMatchObject({
			color: d.color,
			eyes: "visor",
			hat: d.hat,
		});
	});

	it("rejects colours that are not #rrggbb (CSS injection, short hex)", () => {
		for (const color of ["#abc", "#abcdefff", "url(x)", "#12345g", " #123456"]) {
			expect(normalizeLook({ color }, "s").color).toBe(defaultLook("s").color);
		}
	});

	it("falls back to the seed default for non-objects", () => {
		for (const raw of [null, undefined, "crown", 3])
			expect(normalizeLook(raw, "s")).toEqual(defaultLook("s"));
	});

	it("accepts straw hat", () => {
		expect(normalizeLook({ color: "#3d5bff", eyes: "round", hat: "straw" }, "s")).toMatchObject({
			color: "#3d5bff",
			eyes: "round",
			hat: "straw",
		});
	});
});

describe("defaultLook", () => {
	it("is stable per seed and spreads over the palette", () => {
		expect(defaultLook("abc")).toEqual(defaultLook("abc"));
		const colors = new Set(Array.from({ length: 50 }, (_, i) => defaultLook(`crewmate-${i}`).color));
		expect(colors.size).toBe(CREWMATE_COLORS.length);
	});

	it("default hat is straw", () => {
		expect(defaultLook("any-seed").hat).toBe("straw");
	});
});

describe("randomLook", () => {
	it("stays in range at the rand() boundaries", () => {
		for (const r of [0, 0.999999, 1])
			expect(
				normalizeLook(
					randomLook(() => r),
					"x",
				),
			).toEqual(randomLook(() => r));
	});
});

describe("shade", () => {
	it("reaches white and black at the extremes and clamps beyond", () => {
		expect(shade("#3d5bff", 1)).toBe("#ffffff");
		expect(shade("#3d5bff", -1)).toBe("#000000");
		expect(shade("#3d5bff", 5)).toBe("#ffffff");
		expect(shade("#3d5bff", 0)).toBe("#3d5bff");
		expect(shade("#000000", 0.5)).toBe("#808080");
	});
});

describe("tools and outfits", () => {
	it("old looks without tool/outfit get none, invalid ones fall back without touching the rest", () => {
		expect(normalizeLook({ color: "#3d5bff", eyes: "round", hat: "straw" }, "s")).toMatchObject({
			tool: "none",
			outfit: "none",
		});
		expect(
			normalizeLook({ color: "#3d5bff", eyes: "round", hat: "bicorne", tool: "sword", outfit: "coat" }, "s"),
		).toEqual({
			color: "#3d5bff",
			eyes: "round",
			hat: "bicorne",
			tool: "none",
			outfit: "coat",
			face: "none",
		});
	});
});

describe("face (eyewear)", () => {
	it("old looks without face get none", () => {
		expect(
			normalizeLook({ color: "#3d5bff", eyes: "round", hat: "straw", tool: "pin", outfit: "tie" }, "s").face,
		).toBe("none");
	});

	it("invalid face falls back to the default without touching the other fields", () => {
		for (const face of ["monocle2", 7, null, {}]) {
			expect(
				normalizeLook(
					{ color: "#3d5bff", eyes: "visor", hat: "bicorne", tool: "compass", outfit: "coat", face },
					"s",
				),
			).toEqual({
				color: "#3d5bff",
				eyes: "visor",
				hat: "bicorne",
				tool: "compass",
				outfit: "coat",
				face: defaultLook("s").face,
			});
		}
	});

	it("keeps every valid face", () => {
		for (const face of FACES) expect(normalizeLook({ face }, "s").face).toBe(face);
	});

	it("randomLook can pick any face", () => {
		const seen = new Set(
			Array.from({ length: FACES.length }, (_, i) => randomLook(() => i / FACES.length).face),
		);
		expect(seen.size).toBe(FACES.length);
	});
});

describe("role kits", () => {
	it("every kit is a valid look once merged over a colour and eyes", () => {
		const base = { color: "#22c55e", eyes: "happy" as const };
		for (const k of ROLE_KITS) {
			const merged = { ...base, ...k.kit };
			expect(normalizeLook(merged, "s")).toEqual(merged);
		}
	});

	it("ships the roles, including the ones a recruit answer dresses the crewmate in", () => {
		expect(ROLE_KITS.map((k) => k.label)).toEqual([
			"Captain",
			"Sales",
			"Reviewer",
			"Fixer",
			"Lookout",
			"Scribe",
			"Lighthouse keeper",
			"Straw hat duck",
			"Swordsman duck",
		]);
	});
});

describe("look labels follow the language", () => {
	it("reads the catalog when asked, so a language switch reaches the tables", async () => {
		expect(HAT_LABELS.cap).toBe("Cap");
		const pt = await inLocale("pt-BR", () => [
			HAT_LABELS.cap,
			ROLE_KITS[0].label,
			m.crew_workspace_look_hat_cap(),
		]);
		expect(pt[0]).toBe(pt[2]);
		expect(pt[0]).not.toBe("Cap");
		expect(pt[1]).not.toBe("Captain");
	});
});

describe("paint", () => {
	const look = { ...defaultLook("s"), color: "#22c55e", hat: "crown", outfit: "coat" };

	it("normalizeLook keeps valid slots lower-cased and drops unknown slots and bad colours", () => {
		const paint = {
			hat: "#ABCDEF",
			outfit_accent: "#123456",
			cape: "#ffffff",
			tool: "red",
			eyes: "#12345",
			cheeks: 7,
		};
		expect(normalizeLook({ ...look, paint }, "s").paint).toEqual({
			hat: "#abcdef",
			outfit_accent: "#123456",
		});
		expect("paint" in normalizeLook({ ...look, paint: { hat: "url(x)" } }, "s")).toBe(false);
		expect("paint" in normalizeLook({ ...look, paint: "hat" }, "s")).toBe(false);
	});

	it("an unpainted look draws every piece in its own colours; painting one slot changes only that slot", () => {
		const plain = resolvePaint(look);
		expect(plain.hat).toBe(PIECE_PAINT.hat.crown[0]);
		expect(plain.outfit_accent).toBe(PIECE_PAINT.outfit.coat[1]);
		const painted = resolvePaint({ ...look, paint: withPaint(undefined, "hat", "#ABCDEF") });
		expect(painted).toEqual({ ...plain, hat: "#abcdef" });
		expect(isPainted({ ...look, paint: { hat: "#abcdef" } }, "hat")).toBe(true);
		expect(isPainted(look, "hat")).toBe(false);
	});

	it("paint on a slot the look does not wear is kept, not drawn, and comes back when the piece does", () => {
		const bare = { ...look, tool: "none", paint: { tool: "#abcdef" } };
		expect(resolvePaint(bare).tool).toBeUndefined();
		expect(resolvePaint({ ...bare, tool: "wrench" }).tool).toBe("#abcdef");
	});

	it("the duck kits are valid looks on their own, with the colour and eyes they carry", () => {
		for (const id of ["straw-duck", "sword-duck"]) {
			const kit = ROLE_KITS.find((k) => k.id === id).kit;
			expect(kit).toMatchObject({ color: "#eab308", eyes: "dots" });
			expect(normalizeLook(kit, "s")).toEqual(kit);
		}
	});
});
