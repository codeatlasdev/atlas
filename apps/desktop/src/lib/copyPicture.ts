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

/**
 * Called inside the press, with the bytes still on their way: WebKit drops the permission across an await. Rejects also
 * when the picture cannot be decoded, which WebKit's own write does not always say.
 */
export async function copyPicture(bytes: Promise<Blob>): Promise<void> {
	const png = bytes.then(asPng);
	await Promise.all([navigator.clipboard.write([new ClipboardItem({ "image/png": png })]), png]);
}
