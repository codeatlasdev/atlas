/**
 * Owns: a picture on the clipboard. WebKit takes only PNG (`ClipboardItem.supports`), while agents and screenshots make
 * WebP and JPEG, so anything else is drawn again as PNG first.
 */
async function asPng(blob: Blob): Promise<Blob> {
	if (blob.type === "image/png") return blob;
	const bitmap = await createImageBitmap(blob);
	const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
	canvas.getContext("2d")!.drawImage(bitmap, 0, 0);
	bitmap.close();
	return canvas.convertToBlob({ type: "image/png" });
}

/** Called inside the press, with the bytes still on their way: WebKit drops the permission across an await. */
export const copyPicture = (bytes: Promise<Blob>): Promise<void> =>
	navigator.clipboard.write([new ClipboardItem({ "image/png": bytes.then(asPng) })]);
