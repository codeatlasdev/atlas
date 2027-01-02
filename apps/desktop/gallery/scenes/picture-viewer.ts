import { scene } from "../scene.ts";

/** A PNG of one colour, made in the page: what an agent's screenshot is to the clipboard. */
function shot(): Promise<Blob> {
	const canvas = document.createElement("canvas");
	canvas.width = 800;
	canvas.height = 500;
	const ink = canvas.getContext("2d")!;
	ink.fillStyle = "#2fa77b";
	ink.fillRect(0, 0, 800, 500);
	return new Promise((done) => canvas.toBlob((blob) => done(blob!), "image/png"));
}

const picture = (hash: string) => ({
	hash,
	mime: "image/png",
	width: 800,
	height: 500,
	bytes: 9000,
	origin: "browser",
	target: "localhost:3000/cart",
});

/** The picture viewer over a conversation: copy, save and what they answer. */
export default scene({
	component: () => import("../PictureViewerScene.svelte"),
	props: {
		source: { load: async () => URL.createObjectURL(await shot()), read: shot, open() {} },
		all: [{ picture: picture("a") }, { picture: { ...picture("b"), target: "localhost:3000/checkout" } }],
	},
	backend: {},
});
