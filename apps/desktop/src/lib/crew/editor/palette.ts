/**
 * The colours the look editor offers, and "Surprise me": a harmonious set of colours for the pieces a crewmate wears.
 * The names are catalog messages read through getters, so a language switch reaches them (the i18n `frozen` rule).
 */
import { m } from "#lib/i18n/m.ts";
import { CHEEK, type CrewmateLook, type Paint } from "#lib/crew/look.ts";
import { PAINT_PARTS, slotsOf } from "#lib/crew/editor/lookEdit.ts";

export interface Swatch {
	hex: string;
	readonly label: string;
}

/** The body colours first (CREWMATE_COLORS, same order), then the metals, woods and neutrals pieces are made of. */
export const SWATCHES: readonly Swatch[] = [
	{
		hex: "#3d5bff",
		get label() {
			return m.crew_workspace_editor_color_blue();
		},
	},
	{
		hex: "#38bdf8",
		get label() {
			return m.crew_workspace_editor_color_sky();
		},
	},
	{
		hex: "#8b5cf6",
		get label() {
			return m.crew_workspace_editor_color_violet();
		},
	},
	{
		hex: "#ec4899",
		get label() {
			return m.crew_workspace_editor_color_pink();
		},
	},
	{
		hex: "#f43f5e",
		get label() {
			return m.crew_workspace_editor_color_raspberry();
		},
	},
	{
		hex: "#f97316",
		get label() {
			return m.crew_workspace_editor_color_orange();
		},
	},
	{
		hex: "#eab308",
		get label() {
			return m.crew_workspace_editor_color_yellow();
		},
	},
	{
		hex: "#22c55e",
		get label() {
			return m.crew_workspace_editor_color_green();
		},
	},
	{
		hex: "#14b8a6",
		get label() {
			return m.crew_workspace_editor_color_teal();
		},
	},
	{
		hex: "#e5484d",
		get label() {
			return m.crew_workspace_editor_color_red();
		},
	},
	{
		hex: "#1c2b5a",
		get label() {
			return m.crew_workspace_editor_color_navy();
		},
	},
	{
		hex: "#d6a84a",
		get label() {
			return m.crew_workspace_editor_color_gold();
		},
	},
	{
		hex: "#aab4c3",
		get label() {
			return m.crew_workspace_editor_color_silver();
		},
	},
	{
		hex: "#9b6236",
		get label() {
			return m.crew_workspace_editor_color_wood();
		},
	},
	{
		hex: "#f1e4c2",
		get label() {
			return m.crew_workspace_editor_color_cream();
		},
	},
	{
		hex: "#f4f5f8",
		get label() {
			return m.crew_workspace_editor_color_white();
		},
	},
	{
		hex: "#18181f",
		get label() {
			return m.crew_workspace_editor_color_black();
		},
	},
];

/** [hue 0..360, saturation 0..1, lightness 0..1] of a `#rrggbb`. */
export function toHsl(hex: string): [number, number, number] {
	const n = Number.parseInt(hex.slice(1), 16);
	const r = ((n >> 16) & 255) / 255;
	const g = ((n >> 8) & 255) / 255;
	const b = (n & 255) / 255;
	const max = Math.max(r, g, b);
	const min = Math.min(r, g, b);
	const l = (max + min) / 2;
	const d = max - min;
	if (d === 0) return [0, 0, l];
	const s = d / (1 - Math.abs(2 * l - 1));
	const h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
	return [(h * 60 + 360) % 360, s, l];
}

/** The `#rrggbb` of a hue (any number of degrees), saturation and lightness (both clamped to 0..1). */
export function fromHsl(hue: number, sat: number, light: number): string {
	const h = (((hue % 360) + 360) % 360) / 60;
	const s = Math.max(0, Math.min(1, sat));
	const l = Math.max(0, Math.min(1, light));
	const c = (1 - Math.abs(2 * l - 1)) * s;
	const x = c * (1 - Math.abs((h % 2) - 1));
	const [r, g, b] =
		h < 1
			? [c, x, 0]
			: h < 2
				? [x, c, 0]
				: h < 3
					? [0, c, x]
					: h < 4
						? [0, x, c]
						: h < 5
							? [x, 0, c]
							: [c, 0, x];
	const off = l - c / 2;
	const ch = (v: number) =>
		Math.round((v + off) * 255)
			.toString(16)
			.padStart(2, "0");
	return `#${ch(r)}${ch(g)}${ch(b)}`;
}

const INK = "#17172b";
const METALS = ["#d6a84a", "#c5cdd9", "#f4ecd4"] as const;
const WOOD = "#9b6236";

/** Distance between two hues in degrees, 0..180. */
const hueGap = (a: number, b: number) => {
	const d = Math.abs(a - b) % 360;
	return d > 180 ? 360 - d : d;
};

/**
 * A set of colours that go together for what `look` wears: its body colour picks two partner hues from a colour-wheel
 * scheme (complementary, triad, split or analogous); main colours are rich or deep tones of those hues or ink, accents are
 * metals or pale tints, and a main that would vanish into the body is moved off it. Only the pieces worn, the eyes and the
 * cheeks get a colour. `rand` makes it testable.
 */
export function harmonize(look: CrewmateLook, rand: () => number = Math.random): Paint {
	const pick = <T>(xs: readonly T[]): T => xs[Math.min(xs.length - 1, Math.floor(rand() * xs.length))];
	const range = (lo: number, hi: number) => lo + (hi - lo) * rand();
	const [bodyHue, , bodyLight] = toHsl(look.color);
	const [offA, offB] = pick([
		[180, 150],
		[120, 240],
		[150, 210],
		[30, -30],
		[180, 30],
	] as const);
	const hueA = bodyHue + offA;
	const hueB = bodyHue + offB;
	const vivid = (h: number) => fromHsl(h, range(0.62, 0.8), range(0.48, 0.58));
	const deep = (h: number) => fromHsl(h, range(0.5, 0.68), range(0.2, 0.3));
	const pale = (h: number) => fromHsl(h, range(0.55, 0.8), range(0.82, 0.9));

	/** A main colour in the body's hue and lightness is lost against it: push it to the other side of the body's lightness. */
	const apart = (hex: string) => {
		const [h, s, l] = toHsl(hex);
		if (s > 0.15 && hueGap(h, bodyHue) < 28 && Math.abs(l - bodyLight) < 0.22)
			return fromHsl(
				h,
				s,
				bodyLight > 0.5 ? Math.max(0.14, bodyLight - 0.3) : Math.min(0.9, bodyLight + 0.3),
			);
		return hex;
	};
	/** An accent as light as its main does not read: take a metal or ink, whichever is on the other side. */
	const contrast = (main: string, accent: string) =>
		Math.abs(toHsl(main)[2] - toHsl(accent)[2]) >= 0.2 ? accent : toHsl(main)[2] > 0.5 ? INK : "#f4ecd4";

	const paint: Paint = {};
	const set = (slot: keyof Paint, hex: string) => void (paint[slot] = hex.toLowerCase());

	for (const part of PAINT_PARTS) {
		const id = look[part];
		if (id === "none") continue;
		const [mainSlot, accentSlot] = slotsOf(part);
		let main: string;
		let accent: string;
		if (part === "hat") {
			main = apart(pick([vivid(hueA), deep(hueA), deep(hueB), INK]));
			accent = contrast(main, pick([pick(METALS), pale(hueB), vivid(hueB)]));
		} else if (part === "outfit") {
			main = apart(pick([deep(hueA), deep(hueB), vivid(hueB), INK]));
			accent = contrast(main, pick([pick(METALS), pale(hueA)]));
		} else if (part === "tool") {
			main = pick([pick(METALS), WOOD, deep(hueA)]);
			accent = contrast(main, pick([vivid(hueB), vivid(hueA), "#e5484d"]));
		} else if (id === "duckbill" || id === "duckbill-scar") {
			main = fromHsl(range(20, 48), 0.95, 0.55); // a bill is orange
			accent = fromHsl(range(345, 360), 0.6, 0.25); // and the mouth inside it dark red
		} else if (id === "eyepatch") {
			main = pick([INK, deep(hueA)]);
			accent = main; // patch and strap are one cloth
		} else {
			main = pick([INK, METALS[0], METALS[1]]); // frames
			accent = pale(hueB); // lenses
		}
		set(mainSlot, main);
		set(accentSlot, accent);
	}

	set("eyes", fromHsl(bodyHue, 0.45, 0.14));
	set("cheeks", rand() < 0.5 ? CHEEK : fromHsl(hueA, 0.85, 0.74));
	return paint;
}
