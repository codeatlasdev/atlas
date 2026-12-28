/** The message box as `ChatState` uses it, for a test with no view: its words and pictures. */
interface Box {
	text: string;
	images: { id: string; name: string; url: string }[];
	read(): { value: string; start: number; end: number };
	write(value: string): void;
	prepend(before: string, pictures?: Box["images"]): void;
	focus(): void;
}

export function chatBox(): Box {
	const box: Box = {
		text: "",
		images: [],
		read: () => ({ value: box.text, start: box.text.length, end: box.text.length }),
		write: (value) => void (box.text = value),
		prepend(before, pictures = []) {
			box.images = [...pictures, ...box.images];
			box.text = before && box.text ? `${before}\n${box.text}` : before || box.text;
		},
		focus() {},
	};
	return box;
}
