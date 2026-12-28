// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Seen 2026-12-28 on Linux without a speech synthesizer: its sentence stood in the message box, which grew to four lines.
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { toast } from "@codeatlasdev/ui";
import { m } from "#lib/i18n/m.ts";

const { flushSync, mount, unmount } = await import("svelte");
const { default: ReadAloudToggle } = await import("./ReadAloudToggle.svelte");

let view;
afterEach(() => {
	unmount(view);
	for (const { id } of [...toast.items]) toast.remove(id);
	document.body.innerHTML = "";
});

function shown(available) {
	const asked = [];
	const chat = {
		speech: { available, speaking: false, announce: "", stop() {} },
		readsAloud: () => false,
		setReadAloud: (on) => asked.push(on),
	};
	view = mount(ReadAloudToggle, { target: document.body, props: { chat } });
	flushSync();
	return { button: document.querySelector("[role=switch]"), asked };
}

test("a system that cannot speak says so when asked, not in the message box", () => {
	const { button, asked } = shown(false);
	expect(document.body.textContent).not.toContain(m.crew_voice_read_aloud_unavailable());
	// Off, but reachable by keyboard and with its reason for a screen reader.
	expect(button.disabled).toBe(false);
	expect(button.getAttribute("aria-disabled")).toBe("true");
	expect(button.title).toBe(m.crew_voice_read_aloud_unavailable());
	button.click();
	expect(asked).toEqual([]);
	expect(toast.items.map((t) => t.message)).toEqual([m.crew_voice_read_aloud_unavailable()]);
});

test("the switch has its name and turns reading aloud on", () => {
	const { button, asked } = shown(true);
	expect(button.getAttribute("aria-label")).toBe(m.crew_voice_read_aloud());
	button.click();
	expect(asked).toEqual([true]);
	expect(toast.items).toEqual([]);
});
