// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { loadStyles, loops } from "../../test/motion.ts";

// Incident (PR #1559, the idle gate on llvmpipe): the breathing dot of the live row, the one loop of the chat, painted 60
// frames a second for as long as a turn ran: 318 % of a core while an answer streamed and 293 % while the engine said
// nothing, against 72 % and 13 % with the dot still. On Linux a running turn may blink (`steps`), never move smoothly.
// Real components, real compiled CSS, every state of the gallery: project chats and crew chats.
const { flushSync, mount, unmount } = await import("svelte");
const { default: Chat } = await import("./chat/Chat.svelte");
const { STATES } = await import("./chat/gallery/states.ts");

const src = (p: string) => new URL(p, import.meta.url).pathname;
const styles = [...new Bun.Glob("chat/*.svelte").scanSync(src("."))].map((f) => src(f));
let done: (() => void)[] = [];
afterEach(() => {
	done.forEach((f) => f());
	done = [];
	document.documentElement.classList.remove("linux");
});

test("on Linux no state of a chat loops smoothly, a project's or a crew's", async () => {
	// app.html marks Linux on <html>.
	document.documentElement.classList.add("linux");
	done.push(await loadStyles(styles, [src("../app.css")]));
	const smooth: string[] = [];
	const blinking = { project: 0, crew: 0 };
	for (const [name, state] of Object.entries(STATES)) {
		// The gallery draws the crew's chat; a project's is the same states with no crewmate.
		for (const place of ["crew", "project"] as const) {
			const target = document.createElement("div");
			document.body.append(target);
			const props = state();
			if (place === "project")
				Object.assign(props, {
					crewmate: undefined,
					project: { name: "loja-orbita" },
				});
			const app = flushSync(() => mount(Chat, { target, props }));
			for (const l of loops(target)) {
				if (l.count !== Infinity) continue;
				if (!l.timing.startsWith("step")) smooth.push(`${place} ${name}: ${l.label} ${l.name} ${l.timing}`);
				else if (l.name.endsWith("breathe")) blinking[place]++;
			}
			unmount(app);
			target.remove();
		}
	}
	expect(smooth).toEqual([]);
	// The working dot still says that something runs, in both places.
	expect(blinking.project).toBeGreaterThan(0);
	expect(blinking.crew).toBeGreaterThan(0);
});
