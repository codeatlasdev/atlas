/** Owns: picked, pasted or dropped files as the pictures a message box holds. */
import type { Attachment } from "./draft.ts";

/** So its box is reserved in its own shape before it is drawn. */
async function sizeOf(file: File): Promise<Pick<Attachment, "width" | "height">> {
	try {
		const { width, height } = await createImageBitmap(file);
		return { width, height };
	} catch {
		// Not decodable here: drawn in the usual shape.
		return {};
	}
}

/** The pictures among `files`, as the box holds them. */
export const asDataUrls = (files: File[]): Promise<Attachment[]> =>
	Promise.all(
		files
			.filter((file) => file.type.startsWith("image/"))
			.map(async (file) => {
				const size = await sizeOf(file);
				return new Promise<Attachment>((done, failed) => {
					const reader = new FileReader();
					reader.onload = () =>
						done({ id: crypto.randomUUID(), name: file.name, url: reader.result as string, ...size });
					reader.onerror = () => failed(reader.error);
					reader.readAsDataURL(file);
				});
			}),
	);
