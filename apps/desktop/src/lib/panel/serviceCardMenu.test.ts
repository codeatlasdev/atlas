// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// Alpha.32 audit ("botao direito n faz nada"): a right-click on a service card did nothing. It now offers the card's
// own actions. Real card and real kit menu.
tauriMock("@tauri-apps/api/core", () => ({ invoke: async () => null }));
// Dynamic imports on purpose: the Svelte loader of test/setup.ts and the Tauri mock must exist before these load.
await (
	await import("../../../test/uiKit.ts")
).useRealKit(
	"Tooltip",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
);
const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: ServiceCard } = await import("./ServiceCard.svelte");

const done = [];
afterEach(() => {
	done.splice(0).forEach((d) => d());
	document.body.innerHTML = "";
});

function card(service, running = true) {
	const calls = [];
	const call = (name) => (arg) => calls.push(arg === undefined ? name : `${name} ${arg}`);
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(ServiceCard, {
			target,
			props: {
				projectId: "p",
				service: { name: "web", restarts: 0, url: null, ...service },
				def: undefined,
				running,
				busy: false,
				focused: false,
				ticker: null,
				colors: { cpu: "#000000", mem: "#000000" },
				onfocus: call("focus"),
				onlogs: call("logs"),
				onterminal: call("terminal"),
				onaction: call("action"),
				onopen: call("open"),
				onopenurl: call("url"),
				oncopyurl: call("copy"),
				onkeynav: () => {},
			},
		}),
	);
	done.push(() => unmount(app));
	return { calls, el: target.querySelector(".card") };
}

const items = () => [...document.querySelectorAll("[role=menu][data-state=open] [role=menuitem]")];
async function rightClick(el) {
	const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 40, clientY: 60 });
	el.dispatchEvent(event);
	for (let i = 0; i < 4; i++) {
		flushSync();
		await tick();
		const { promise, resolve } = Promise.withResolvers();
		requestAnimationFrame(resolve);
		await promise;
	}
	return event;
}

test("right-click on a running service offers restart, stop, logs and terminal, and they run", async () => {
	const c = card({ state: "running" });
	expect((await rightClick(c.el)).defaultPrevented).toBe(true);
	expect(items().map((i) => i.textContent.trim())).toEqual(["Restart", "Stop", "Logs", "Terminal"]);
	items()[0].click();
	flushSync();
	expect(c.calls).toEqual(["action restart_service"]);
});

test("a stopped service with an address offers start and its address actions", async () => {
	const c = card({ state: "stopped", url: "http://web.localhost" });
	await rightClick(c.el);
	const names = items().map((i) => i.textContent.trim());
	expect(names.slice(0, 3)).toEqual(["Start", "Logs", "Terminal"]);
	expect(names.slice(3)).toHaveLength(3);
	items().at(-1).click();
	flushSync();
	expect(c.calls).toEqual(["copy"]);
});
