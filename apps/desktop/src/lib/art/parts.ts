/**
 * The pieces every Atlas scene is composed of (docs/desktop-art.md). A shape is a path and how it is painted; a
 * painter (`Drawing.svelte`) turns `paint` into theme tokens, so no colour is written here.
 */

/**
 * `line` edge; `fill` edge over the raised surface; `ghost` dashed edge of something that is not there; `faint` the
 * world around the subject; `route` the dashed way to it; `accent` the one thing that asks for the person; `wash` soft accent area; `tone` edge in the
 * state colour; `badge` solid state colour; `cut` a symbol cut out of a badge.
 */
export type Paint =
	"line" | "fill" | "ghost" | "faint" | "route" | "accent" | "wash" | "tone" | "badge" | "cut";
export type Shape = [paint: Paint, d: string];

export const line = (d: string): Shape => ["line", d];
export const fill = (d: string): Shape => ["fill", d];
export const ghost = (d: string): Shape => ["ghost", d];
export const faint = (d: string): Shape => ["faint", d];
export const accent = (d: string): Shape => ["accent", d];
export const wash = (d: string): Shape => ["wash", d];
export const tone = (d: string): Shape => ["tone", d];

export const circle = (cx: number, cy: number, r: number) =>
	`M${cx - r} ${cy}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0z`;
export const box = (x: number, y: number, w: number, h: number, r = 4) =>
	`M${x + r} ${y}h${w - 2 * r}a${r} ${r} 0 0 1 ${r} ${r}v${h - 2 * r}a${r} ${r} 0 0 1 ${-r} ${r}h${2 * r - w}a${r} ${r} 0 0 1 ${-r} ${-r}v${2 * r - h}a${r} ${r} 0 0 1 ${r} ${-r}z`;

/* ── The badge: how the state ends. Bottom right of the 64 x 64 subject. ─────────────────────────── */
const badge = (symbol: string): Shape[] => [
	["badge", circle(50, 50, 11)],
	["cut", symbol],
];
export const check = badge("M44.5 50.5l4 4 7-8");
export const cross = badge("M46 46l8 8m0-8l-8 8");
export const alert = badge("M50 44v7m0 4.6v.4");
export const question = badge("M46.5 47a3.6 3.6 0 1 1 4.8 3.4c-1 .4-1.3 1-1.3 2.1m0 3.5v.2");
export const plus = badge("M50 44.5v11M44.5 50h11");

/* ── Things of the world, each inside the 64 x 64 subject box. ──────────────────────────────────── */

/** A crewmate's head, as in the Crew: round shell, antenna. */
export const head = (paint: (d: string) => Shape): Shape[] => [
	paint("M14 34a18 18 0 0 1 36 0v6a10 10 0 0 1-10 10H24a10 10 0 0 1-10-10z"),
	paint("M32 16V9"),
	paint(circle(32, 6.5, 2.5)),
];

export const folder = (paint: (d: string) => Shape): Shape =>
	paint("M8 18a4 4 0 0 1 4-4h12l6 6h22a4 4 0 0 1 4 4v24a4 4 0 0 1-4 4H12a4 4 0 0 1-4-4z");

/** A sheet of a file with its folded corner. */
export const sheet: Shape[] = [
	fill("M14 8a4 4 0 0 1 4-4h20l12 12v40a4 4 0 0 1-4 4H18a4 4 0 0 1-4-4z"),
	line("M38 4v8a4 4 0 0 0 4 4h8"),
];

/** A window of a program: frame and title bar. */
export const windowFrame: Shape[] = [
	fill(box(5, 10, 54, 44, 6)),
	line("M5 21h54"),
	faint("M11 15.5h.1m4 0h.1m4 0h.1"),
];

/** A crew server: three units with their lights. `paint` draws the units. */
export const rack = (paint: (d: string) => Shape, x = 16, y = 8, w = 32): Shape[] =>
	[0, 16, 32].flatMap((dy) => [
		paint(box(x, y + dy, w, 13, 3)),
		faint(`M${x + w / 2} ${y + dy + 6.5}h${w / 2 - 5}`),
		line(`M${x + 6} ${y + dy + 6.5}h.1`),
	]);

export const magnifier: Shape[] = [fill(circle(28, 28, 19)), line("M42 42l14 14")];

/** A git graph: the trunk with its commits, bottom to top. */
export const trunk: Shape[] = [line("M20 58V6"), fill(circle(20, 50, 4)), fill(circle(20, 14, 4))];

export const bell: Shape[] = [
	fill("M14 46c5-4 6-9 6-18a12 12 0 0 1 24 0c0 9 1 14 6 18z"),
	line("M32 16v-6M27 52a5 5 0 0 0 10 0"),
];

export const parcel: Shape[] = [
	fill("M10 22l22-12 22 12v24L32 58 10 46z"),
	line("M10 22l22 12 22-12M32 34v24"),
	accent("M21 16l22 12v9"),
];

export const funnel: Shape[] = [fill("M8 10h48L37 33v18l-10 6V33z")];

/* ── The world around a subject, on the 160 x 112 stage. It is left out of the small mark. ───────── */

/** The sea the whole world floats on. */
export const sea: Shape[] = [
	faint("M10 98q10-4 20 0t20 0 20 0 20 0 20 0 20 0 20 0"),
	faint("M34 106q10-3 20 0t20 0 20 0 20 0"),
];
/** A charted route arriving from the left, with where it set out. */
export const routeIn: Shape[] = [faint(circle(9, 84, 2.5)), ["route", "M14 83c20-2 10-27 34-27"]];
/** A route going on to the right. */
export const routeOn: Shape[] = [["route", "M112 56c22 0 14-24 36-26"], faint(circle(152, 30, 2.5))];
/** Far stars over open water. */
export const stars = faint("M26 24h.1M134 20h.1M40 48h.1M122 70h.1M18 60h.1M144 62h.1");
/** A harbour quay with its posts. */
export const quay: Shape[] = [faint("M8 90h34M16 90v-9m14 9v-9M118 90h34M130 90v-9m14 9v-9")];
