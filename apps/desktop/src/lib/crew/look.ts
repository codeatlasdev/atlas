/**
 * What a crewmate looks like: body colour, eye style, hat, tool, outfit and eyewear. Pure data, no DOM,
 * so the editor, the avatar and persisted settings share one definition. The words (option names) are in
 * lookLabels.ts, so the avatar does not carry them.
 */

export const CREWMATE_COLORS = [
	"#3d5bff", // Atlas blue
	"#38bdf8",
	"#8b5cf6",
	"#ec4899",
	"#f43f5e",
	"#f97316",
	"#eab308",
	"#22c55e",
	"#14b8a6",
] as const;

export const EYE_STYLES = ["round", "dots", "happy", "visor", "cyclops", "sleepy"] as const;
export type EyeStyle = (typeof EYE_STYLES)[number];

export const HATS = [
	"none",
	"straw",
	"cap",
	"beanie",
	"tophat",
	"crown",
	"party",
	"wizard",
	"headphones",
	"antenna",
	"bicorne",
	"bandana",
	"kerchief",
] as const;
export type Hat = (typeof HATS)[number];

/** What the crewmate holds in its right hand. Each tool has its own "working" gesture (rig.ts). */
export const TOOLS = [
	"none",
	"compass",
	"spyglass",
	"wrench",
	"quill",
	"magnifier",
	"megaphone",
	"pin",
	"lantern",
	"swords",
] as const;
export type Tool = (typeof TOOLS)[number];

/** Clothing drawn over the lower half of the shell. */
export const OUTFITS = ["none", "scarf", "coat", "apron", "satchel", "tie", "vest", "sash"] as const;
export type Outfit = (typeof OUTFITS)[number];

/**
 * Drawn over the face (CrewmateFaceGear.svelte), shown at every size: eyewear, or a duck bill, which is the crewmate's mouth
 * (it opens when the crewmate needs you).
 */
export const FACES = [
	"none",
	"eyepatch",
	"monocle",
	"round-glasses",
	"sunglasses",
	"goggles",
	"duckbill",
	"duckbill-scar",
] as const;
export type Face = (typeof FACES)[number];

/** A face that replaces the crewmate's mouth. */
export const isBill = (face: Face) => face === "duckbill" || face === "duckbill-scar";

/**
 * The colours a person can set apart from the body: a main and an accent colour for each piece, and the eyes and cheeks.
 * Stored sparse (`paint` on the look holds only what was changed); every slot left out draws in its piece's own colours.
 */
export const PAINT_SLOTS = [
	"hat",
	"hat_accent",
	"outfit",
	"outfit_accent",
	"tool",
	"tool_accent",
	"face",
	"face_accent",
	"eyes",
	"cheeks",
] as const;
export type PaintSlot = (typeof PAINT_SLOTS)[number];
export type Paint = Partial<Record<PaintSlot, string>>;

/** A piece that takes a main and an accent colour. */
export type PaintPart = "hat" | "outfit" | "tool" | "face";

export interface CrewmateLook {
	color: string;
	eyes: EyeStyle;
	hat: Hat;
	tool: Tool;
	outfit: Outfit;
	face: Face;
	/** Colours changed from the pieces' own; absent or empty: every piece in its own colours. */
	paint?: Paint;
}

const HEX = /^#[0-9a-f]{6}$/i;

/**
 * A default colour: a hex, or a colour that follows the body (`body`: the crewmate's own colour; `glow`: its light tint,
 * `shade(color, 0.55)`).
 */
type Swatch = string | "body" | "glow";

/** Each piece's own main and accent colours, what it is drawn in until a person paints it. Today's look, unchanged. */
export const PIECE_PAINT: {
	hat: Record<Exclude<Hat, "none">, [main: Swatch, accent: Swatch]>;
	outfit: Record<Exclude<Outfit, "none">, [main: Swatch, accent: Swatch]>;
	tool: Record<Exclude<Tool, "none">, [main: Swatch, accent: Swatch]>;
	face: Record<Exclude<Face, "none">, [main: Swatch, accent: Swatch]>;
} = {
	hat: {
		straw: ["#e8c36a", "body"], // straw, band
		cap: ["#ef4444", "#b91c1c"], // crown, brim and button
		beanie: ["#f59e0b", "#fde68a"], // knit, pom
		tophat: ["#18181b", "#dc2626"], // hat, band
		crown: ["#facc15", "#ef4444"], // gold, gems
		party: ["#ec4899", "#fde047"], // cone, stripes
		wizard: ["#6d28d9", "#fde047"], // hat, star
		headphones: ["#3f3f46", "glow"], // cups and band, lights
		antenna: ["#3f3f46", "glow"], // stalk, beacon
		bicorne: ["#f1e4c2", "body"], // chart paper, band and cockade
		bandana: ["body", "#ffffff"], // cloth, dots
		kerchief: ["#1d1d24", "#3fa34d"], // cloth, hair
	},
	outfit: {
		scarf: ["#e5484d", "#ffffff"], // wool, stripes
		coat: ["#1c2b5a", "#e8c36a"], // coat, gold trim and buttons
		apron: ["#c69a6d", "#6b7686"], // leather, tools in the pocket
		satchel: ["#9b6236", "#e8c36a"], // bag and strap, buckle
		tie: ["#14142b", "glow"], // tie, stripes
		vest: ["#d93636", "#f6d55c"], // vest, buttons
		sash: ["#3fa34d", "#f4f5f8"], // sash, shirt
	},
	tool: {
		compass: ["#d6a84a", "#e5484d"], // brass, needle
		spyglass: ["#d6a84a", "#7a4b2a"], // brass, leather
		wrench: ["#aab4c3", "#6b7686"], // steel, shadow
		quill: ["#fbfbff", "#14142b"], // feather, nib
		magnifier: ["#14142b", "#7a4b2a"], // rim, handle
		megaphone: ["#f2f3f7", "glow"], // horn, mouth and sound
		pin: ["#e5484d", "#14142b"], // head, needle
		lantern: ["#14142b", "#ff9f1a"], // frame, flame
		swords: ["#1f1f27", "#d6a84a"], // scabbards (painted: all three), guards
	},
	face: {
		eyepatch: ["#14142b", "#14142b"], // patch, strap
		monocle: ["#d6a84a", "#bfe6ff"], // rim and chain, lens
		"round-glasses": ["#14142b", "#bfe6ff"], // frames, lenses
		sunglasses: ["#14142b", "#ffffff"], // frames and lenses, glint
		goggles: ["#d6a84a", "#9be7ff"], // brass, lenses
		duckbill: ["#ffa41b", "#7a1f2b"], // bill, inside of the mouth
		"duckbill-scar": ["#ffa41b", "#14142b"], // bill, scar
	},
};

/** The eyes' and cheeks' own colours. */
export const EYE_INK = "#14142b";
export const CHEEK = "#ff7aa8";

function swatch(s: Swatch, body: string): string {
	return s === "body" ? body : s === "glow" ? shade(body, 0.55) : s;
}

/** The two default colours of the piece `part` wears, `null` when it wears nothing. */
export function pieceDefaults(look: CrewmateLook, part: PaintPart): [main: string, accent: string] | null {
	const id = look[part];
	if (id === "none") return null;
	const pair = (PIECE_PAINT[part] as Record<string, [Swatch, Swatch]>)[id];
	return pair ? [swatch(pair[0], look.color), swatch(pair[1], look.color)] : null;
}

/** Every slot's colour as it is drawn: the painted one, else the piece's own. A piece that is `none` has none. */
export function resolvePaint(
	look: CrewmateLook,
): Partial<Record<PaintSlot, string>> & { eyes: string; cheeks: string } {
	const out: Partial<Record<PaintSlot, string>> & { eyes: string; cheeks: string } = {
		eyes: look.paint?.eyes ?? EYE_INK,
		cheeks: look.paint?.cheeks ?? CHEEK,
	};
	for (const part of ["hat", "outfit", "tool", "face"] as const) {
		const d = pieceDefaults(look, part);
		if (!d) continue;
		out[part] = look.paint?.[part] ?? d[0];
		out[`${part}_accent`] = look.paint?.[`${part}_accent`] ?? d[1];
	}
	return out;
}

/** Whether `slot` is painted (differs from the piece's own colour). */
export const isPainted = (look: CrewmateLook, slot: PaintSlot) => look.paint?.[slot] !== undefined;

/** `paint` with `slot` set to `hex`, or cleared when `hex` is `null`; `undefined` when nothing is left painted. */
export function withPaint(paint: Paint | undefined, slot: PaintSlot, hex: string | null): Paint | undefined {
	const next: Paint = { ...paint };
	if (hex === null) delete next[slot];
	else next[slot] = hex.toLowerCase();
	return Object.keys(next).length ? next : undefined;
}

function hash(seed: string): number {
	let h = 0;
	for (let i = 0; i < seed.length; i++) h = (h * 31 + seed.charCodeAt(i)) >>> 0;
	return h;
}

/** Stable look for a crewmate that never customised itself. */
export function defaultLook(seed: string): CrewmateLook {
	return {
		color: CREWMATE_COLORS[hash(seed) % CREWMATE_COLORS.length],
		eyes: "round",
		hat: "straw",
		tool: "none",
		outfit: "none",
		face: "none",
	};
}

/**
 * Persisted/remote looks are untrusted: keep every valid field, replace each
 * invalid one with the seed's default (a bad hat must not reset the colour).
 */
export function normalizeLook(raw: unknown, seed: string): CrewmateLook {
	const d = defaultLook(seed);
	if (!raw || typeof raw !== "object") return d;
	const r = raw as Record<string, unknown>;
	return {
		color: typeof r.color === "string" && HEX.test(r.color) ? r.color.toLowerCase() : d.color,
		eyes: EYE_STYLES.includes(r.eyes as EyeStyle) ? (r.eyes as EyeStyle) : d.eyes,
		hat: HATS.includes(r.hat as Hat) ? (r.hat as Hat) : d.hat,
		tool: TOOLS.includes(r.tool as Tool) ? (r.tool as Tool) : d.tool,
		outfit: OUTFITS.includes(r.outfit as Outfit) ? (r.outfit as Outfit) : d.outfit,
		face: FACES.includes(r.face as Face) ? (r.face as Face) : d.face,
		...normalizePaint(r.paint),
	};
}

/** `{paint}` with every valid slot kept (a known slot, a `#rrggbb`), lower-cased; `{}` when none is left. */
function normalizePaint(raw: unknown): { paint?: Paint } {
	if (!raw || typeof raw !== "object") return {};
	const paint: Paint = {};
	for (const slot of PAINT_SLOTS) {
		const v = (raw as Record<string, unknown>)[slot];
		if (typeof v === "string" && HEX.test(v)) paint[slot] = v.toLowerCase();
	}
	return Object.keys(paint).length ? { paint } : {};
}

export function randomLook(rand: () => number = Math.random): CrewmateLook {
	const pick = <T>(xs: readonly T[]) => xs[Math.min(xs.length - 1, Math.floor(rand() * xs.length))];
	return {
		color: pick(CREWMATE_COLORS),
		eyes: pick(EYE_STYLES),
		hat: pick(HATS),
		tool: pick(TOOLS),
		outfit: pick(OUTFITS),
		face: pick(FACES),
	};
}

/** Mix a #rrggbb colour toward white (amount > 0) or black (amount < 0); amount in [-1, 1]. */
export function shade(hex: string, amount: number): string {
	const a = Math.max(-1, Math.min(1, amount));
	const target = a > 0 ? 255 : 0;
	const n = Number.parseInt(hex.slice(1), 16);
	const ch = (s: number) => {
		const c = (n >> s) & 255;
		return Math.round(c + (target - c) * Math.abs(a))
			.toString(16)
			.padStart(2, "0");
	};
	return `#${ch(16)}${ch(8)}${ch(0)}`;
}
