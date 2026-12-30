// @ts-nocheck bun test runtime types are not part of the app tsconfig
// While an agent works, Enter reaches the running turn where the engine can; ⌘/Ctrl+Enter waits its turn. The box
// says which one Enter will do before it is pressed.
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";

const { flushSync, mount, unmount } = await import("svelte");
const { default: Composer } = await import("./Composer.svelte");
const { m } = await import("#lib/i18n/m.ts");
const { Conversation } = await import("#lib/projectChat/conversation.ts");

let view;
afterEach(async () => {
	await unmount(view);
	localStorage.clear();
	document.body.innerHTML = "";
});

/** What each key press delivered, and by which way. */
function composer(props = {}) {
	const sent: string[] = [];
	view = mount(Composer, {
		target: document.body,
		props: {
			draftKey: "steer",
			onsend: (t) => sent.push(`send:${t}`),
			onsteer: (t) => sent.push(`steer:${t}`),
			...props,
		},
	});
	flushSync();
	const box = document.querySelector("textarea");
	const enter = (value, init = {}) => {
		box.value = value;
		box.dispatchEvent(new Event("input", { bubbles: true }));
		flushSync();
		box.dispatchEvent(
			new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...init }),
		);
		flushSync();
	};
	const under = () => document.querySelector(".under").textContent;
	return { sent, enter, under };
}

test("while the agent works, Enter steers and ⌘Enter queues, and the line says so first", () => {
	const { sent, enter, under } = composer({ working: true });
	expect(under()).toContain(m.chat_steer_hint({ key: "⌘↩" }));
	enter("use pnpm");
	enter("then open a PR", { metaKey: true });
	expect(sent).toEqual(["steer:use pnpm", "send:then open a PR"]);
});

test("an engine that cannot steer queues on Enter and says it queues", () => {
	const { sent, enter, under } = composer({ working: true, onsteer: undefined });
	expect(under()).toContain(m.chat_send_queues());
	enter("use pnpm");
	expect(sent).toEqual(["send:use pnpm"]);
});

test("an idle agent is sent to, and a waiting question is answered, never steered", () => {
	const idle = composer({ working: false });
	idle.enter("hello");
	expect(idle.sent).toEqual(["send:hello"]);
	unmount(view);
	document.body.innerHTML = "";
	const asked = composer({ working: true, answering: true });
	asked.enter("the second one");
	expect(asked.sent).toEqual(["send:the second one"]);
});

test("words steered just as the turn ended go as the next message instead of being lost", async () => {
	const calls: string[] = [];
	const call = async (cmd) => {
		calls.push(cmd);
		if (cmd === "chat_steer") throw Object.assign(new Error("no running turn"), { code: "chat.unsupported" });
		return { state: "accepted", queued: false };
	};
	const words = {
		error: String,
		offline: () => false,
		turnFailed: () => "failed",
		trustFirst: () => "trust",
	};
	const chat = new Conversation("c", call, words, () => {}, { getItem: () => null, setItem: () => {} });
	await chat.steer("use pnpm");
	expect(calls).toEqual(["chat_steer", "chat_send"]);
});
