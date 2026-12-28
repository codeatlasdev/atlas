/** Owns: a marked part of a picture, in fractions of it, and its cut at the picture's own resolution. */
export interface Point {
	x: number;
	y: number;
}
export interface Rect extends Point {
	w: number;
	h: number;
}

/** What the keyboard starts from: the middle of the picture. */
export const MIDDLE: Rect = { x: 0.25, y: 0.25, w: 0.5, h: 0.5 };
const STEP = 0.02;
const within = (v: number, low: number, high: number) => Math.min(high, Math.max(low, v));

/** The rectangle between two corners, inside the picture. */
export function rectOf(a: Point, b: Point): Rect {
	const [ax, ay, bx, by] = [a.x, a.y, b.x, b.y].map((v) => within(v, 0, 1)) as [
		number,
		number,
		number,
		number,
	];
	return { x: Math.min(ax, bx), y: Math.min(ay, by), w: Math.abs(bx - ax), h: Math.abs(by - ay) };
}

/** An arrow key: moves the region, or with `resize` grows and shrinks it from its corner. */
export function nudge(r: Rect, key: string, resize: boolean): Rect {
	const dx = key === "ArrowLeft" ? -STEP : key === "ArrowRight" ? STEP : 0;
	const dy = key === "ArrowUp" ? -STEP : key === "ArrowDown" ? STEP : 0;
	return resize
		? { ...r, w: within(r.w + dx, STEP, 1 - r.x), h: within(r.h + dy, STEP, 1 - r.y) }
		: { ...r, x: within(r.x + dx, 0, 1 - r.w), y: within(r.y + dy, 0, 1 - r.h) };
}

export const cropOf = (r: Rect, width: number, height: number): Rect => ({
	x: Math.round(r.x * width),
	y: Math.round(r.y * height),
	w: Math.max(1, Math.round(r.w * width)),
	h: Math.max(1, Math.round(r.h * height)),
});

/** The region as a PNG of its own, from the URL the viewer already shows. */
export async function crop(url: string, rect: Rect, name: string): Promise<File> {
	const image = new Image();
	image.src = url;
	await image.decode();
	const { x, y, w, h } = cropOf(rect, image.naturalWidth, image.naturalHeight);
	const canvas = document.createElement("canvas");
	canvas.width = w;
	canvas.height = h;
	canvas.getContext("2d")!.drawImage(image, x, y, w, h, 0, 0, w, h);
	const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, "image/png"));
	if (!blob) throw new Error("the region could not be cut");
	return new File([blob], name, { type: "image/png" });
}
