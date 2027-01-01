/**
 * Draws src/lib/assets/contours.svg: the contour lines of an invented island chain, which the first screen of a chat
 * paints in the theme's own color (a CSS mask). Same seed, same file: `bun scripts/gen-contours.ts`.
 */
import { join } from "node:path";

const [W, H, STEP] = [1600, 720, 20];
const LEVELS = [0.18, 0.28, 0.38, 0.48, 0.58, 0.68, 0.78, 0.88];

let seed = 11;
const random = () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646;
const hills = Array.from({ length: 15 }, () => ({
	x: random() * W,
	y: random() * H,
	r: 90 + random() * 190,
	h: 0.35 + random() * 0.6,
}));
const height = (x: number, y: number) =>
	hills.reduce((sum, p) => sum + p.h * Math.exp(-((x - p.x) ** 2 + ((y - p.y) * 1.25) ** 2) / (2 * p.r ** 2)), 0) / 1.9;

type Point = [number, number];
const keyOf = (p: Point) => p.map((n) => n.toFixed(1)).join();

/** Marching squares: the pieces of one level, joined end to end. */
function lines(level: number): Point[][] {
	const next = new Map<string, Point[]>();
	const join2 = (a: Point, b: Point) => {
		for (const [from, to] of [
			[a, b],
			[b, a],
		] as const)
			next.set(keyOf(from), [...(next.get(keyOf(from)) ?? []), to]);
	};
	for (let y = -STEP; y < H + STEP; y += STEP)
		for (let x = -STEP; x < W + STEP; x += STEP) {
			const corners: Point[] = [
				[x, y],
				[x + STEP, y],
				[x + STEP, y + STEP],
				[x, y + STEP],
			];
			const cuts = corners.flatMap((a, i): Point[] => {
				const b = corners[(i + 1) % 4]!;
				const [ha, hb] = [height(...a), height(...b)];
				if (ha < level === hb < level) return [];
				const t = (level - ha) / (hb - ha);
				return [[a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]];
			});
			for (let i = 0; i + 1 < cuts.length; i += 2) join2(cuts[i]!, cuts[i + 1]!);
		}
	const out: Point[][] = [];
	const take = (at: Point): Point | undefined => {
		const to = next.get(keyOf(at))?.pop();
		if (!to) return;
		const back = next.get(keyOf(to))!;
		back.splice(
			back.findIndex((p) => keyOf(p) === keyOf(at)),
			1,
		);
		return to;
	};
	// Open lines first, from an end: a line begun in its middle would come out in two.
	const ends = [...next].sort(([, a], [, b]) => a.length - b.length).map(([key]) => key.split(",").map(Number) as Point);
	for (const start of ends) {
		const line = [start];
		for (let at = take(start); at; at = take(at)) line.push(at);
		if (line.length > 4) out.push(line);
	}
	return out;
}

/** Every other point, through the middles: smooth, and half the bytes. */
function path(line: Point[]): string {
	const points = line.filter((_, i) => i % 2 === 0 || i === line.length - 1);
	const n = (v: number) => String(Math.round(v));
	let d = `M${n(points[0]![0])} ${n(points[0]![1])}`;
	for (let i = 1; i < points.length - 1; i++) {
		const [a, b] = [points[i]!, points[i + 1]!];
		d += `Q${n(a[0])} ${n(a[1])} ${n((a[0] + b[0]) / 2)} ${n((a[1] + b[1]) / 2)}`;
	}
	const last = points.at(-1)!;
	return `${d}L${n(last[0])} ${n(last[1])}`;
}

const d = LEVELS.flatMap(lines).map(path).join("");
const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" fill="none" stroke="#000" stroke-width="1.2"><path d="${d}"/></svg>\n`;
await Bun.write(join(import.meta.dir, "../src/lib/assets/contours.svg"), svg);
console.log(`contours.svg ${(svg.length / 1024).toFixed(1)} KB`);
