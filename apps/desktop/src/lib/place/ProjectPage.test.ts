// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../test/tauri.ts";

// The project's page on the real stores: what waits, who works, and nothing about a team while there is none.
/** A computer was chosen for the project and the list of computers cannot be read. */
let unread = false;
const launched: string[] = [];
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd) => {
		if (cmd === "computers_list" && unread) throw "hostd is not answering";
		if (cmd === "settings_get" && unread) return { runOn: { computer: { shop: "n-build" }, same: {} } };
		if (cmd === "agent_command") launched.push(cmd);
		return cmd === "project_git_info" ? { url: "https://github.com/acme/shop.git" } : {};
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
const uiKit = await import("../../../test/uiKit.ts");
await uiKit.installUiKit();
await uiKit.useRealKit("DropdownMenu", "TextField", "Button");

const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: ProjectPage } = await import("./ProjectPage.svelte");
const { crew } = await import("#lib/stores/crew.svelte.ts");
const { store } = await import("#lib/stores/projects.svelte.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { agents } = await import("#lib/stores/agents.svelte.ts");
const { computers } = await import("#lib/computers/computers.svelte.ts");

const saved = [
	ws.doc.worktrees,
	ws.doc.tabs,
	ws.doc.feed,
	store.projects,
	store.selected,
	ws.view,
	crew.servers,
];
const readComputers = [computers.list, computers.ready, computers.remembered, computers.error];
/** As before anything read the computers: other files of the run leave theirs. */
const forgetComputers = () =>
	([computers.list, computers.ready, computers.remembered, computers.error] = [
		[],
		false,
		undefined,
		undefined,
	]);
let done;
afterEach(() => {
	done?.();
	done = undefined;
	crew.dispose();
});
afterAll(() => {
	[ws.doc.worktrees, ws.doc.tabs, ws.doc.feed, store.projects, store.selected, ws.view, crew.servers] = saved;
	delete agents.status.ask;
	[computers.list, computers.ready, computers.remembered, computers.error] = readComputers;
});

async function render(servers) {
	forgetComputers();
	store.projects = [{ id: "shop", name: "shop", kind: "project", root: "/p/shop", parent: null }];
	store.selected = "shop";
	ws.doc.worktrees = [{ id: "shop", repoId: "shop", path: "/p/shop", name: "shop", isMain: true }];
	ws.doc.tabs = [
		{
			id: "ask",
			worktreeId: "shop",
			kind: "terminal",
			agent: "omp",
			label: "Release notes",
			pty: "p",
			createdAt: 1,
		},
	];
	ws.doc.feed = [];
	agents.status.ask = {
		state: "blocked",
		state_started_at: Date.now(),
		last_message: "Allow: git push",
	};
	crew.servers = servers;
	ws.view = "project";
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(ProjectPage, { target, props: {} }));
	done = () => (unmount(app), target.remove());
	await tick();
	await new Promise((r) => setTimeout(r, 20));
	flushSync();
	return target;
}

test("alone, an agent that asks is waiting for you, and there is no team area", async () => {
	const page = await render([{ key: "", name: "This computer", crewmates: [], ok: true }]);
	expect(page.textContent).toContain("Waiting for you");
	expect(page.textContent).toContain("Allow: git push");
	expect(page.textContent).not.toContain("Board");
	expect(page.textContent).not.toContain("Organization");
});

test("alone, the line of participants says Add instead of a lone plus", async () => {
	const page = await render([{ key: "", name: "This computer", crewmates: [], ok: true }]);
	expect(page.querySelector(".participants").textContent.trim()).toBe("Add");
});

test("a crewmate of this repository working on a server is in the same list, one of another is not", async () => {
	const mate = (id, name, url) => ({
		id,
		name,
		role: `role of ${name}`,
		agent: "omp",
		approval: "ask",
		state: "working",
		status: "active",
		queued: 0,
		running_task: { id: `t-${id}` },
		project: { kind: "git", url },
	});
	const page = await render([
		{
			key: "ssh:box",
			name: "box",
			ok: true,
			conn: "ok",
			crewmates: [
				mate("z", "Zoro", "git@github.com:acme/shop.git"),
				mate("r", "Robin", "git@github.com:acme/blog.git"),
			],
		},
	]);
	const working = page.querySelector("[aria-labelledby=working-title]").textContent;
	expect(working).toContain("Zoro · box");
	expect(working).not.toContain("Robin");
});

test("alone, the first crewmate is offered in one row that can be said no to for good", async () => {
	localStorage.clear();
	const servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
	const page = await render(servers);
	page.querySelector(".invite .dismiss").click();
	flushSync();
	expect(page.querySelector(".invite")).toBeNull();
	done();
	expect((await render(servers)).querySelector(".invite")).toBeNull();
	localStorage.clear();
});

const zoro = {
	id: "z",
	name: "Zoro",
	role: "",
	agent: "omp",
	approval: "ask",
	state: "working",
	status: "active",
	queued: 0,
	project: { kind: "git", url: "git@github.com:acme/shop.git" },
};
const box = [{ key: "ssh:box", name: "box", ok: true, conn: "ok", crewmates: [zoro] }];

test("while the page lists a crewmate's work, what it takes or ends is read again", async () => {
	const read = spyOn(crew, "refreshCrewmateBoardTasks").mockImplementation(async () => {});
	const push = () => crew.onHostEvent({ host: "ssh:box", ev: "crewmate_task", crewmate_id: "z", task: null });
	await render(box);
	await push();
	expect(read).toHaveBeenCalledWith("z");
	done();
	done = undefined;
	read.mockClear();
	await push();
	expect(read).not.toHaveBeenCalled();
	read.mockRestore();
});

test("the words in the box stay until an agent has them", async () => {
	const launch = spyOn(agents, "launch").mockResolvedValue(undefined);
	const page = await render([]);
	const field = page.querySelector("form textarea, form input");
	const send = async () => {
		field.value = "fix the build";
		field.dispatchEvent(new Event("input", { bubbles: true }));
		flushSync();
		field.closest("form").dispatchEvent(new Event("submit", { cancelable: true }));
		await new Promise((r) => setTimeout(r, 20));
		flushSync();
	};
	await send();
	// Started by the person: a chat, unless they chose a terminal.
	expect(launch.mock.calls[0][2]).toEqual({ ask: true, prompt: "fix the build" });
	ws.view = "project";
	expect(field.value).toBe("fix the build");
	launch.mockResolvedValue({ id: "t" });
	await send();
	expect(field.value).toBe("");
	launch.mockRestore();
});

test("a project over SSH names that computer and offers no chat", async () => {
	const page = await render([]);
	store.projects = [
		{ id: "shop", name: "shop", kind: "project", root: "/p/shop", parent: null, host: "ssh:far" },
	];
	await tick();
	flushSync();
	expect(page.querySelector("form").textContent).toContain("far");
	expect(document.body.textContent).not.toContain("New chat");
});

test("a chosen computer that cannot be read: the words stay in the box and nothing starts", async () => {
	unread = true;
	try {
		const page = await render([{ key: "", name: "This computer", crewmates: [], ok: true }]);
		const box = page.querySelector("input[aria-label], textarea[aria-label]");
		box.value = "fix the cart";
		box.dispatchEvent(new Event("input", { bubbles: true }));
		flushSync();
		box.closest("form").dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
		await new Promise((r) => setTimeout(r, 100));
		flushSync();
		expect(box.value).toBe("fix the cart");
		expect(ws.view).toBe("project");
		expect(launched).toEqual([]);
	} finally {
		unread = false;
	}
});

test("a crewmate of a server says where it is and what it does, and a computer that is off says so", async () => {
	const mate = { ...zoro, running_task: { id: "t-z" } };
	const page = await render([{ key: "ssh:box", name: "box", ok: true, conn: "ok", crewmates: [mate] }]);
	const doing = () => page.querySelector(".participants .doing").textContent;
	expect(doing()).toStartWith("box · ");
	expect(doing()).not.toContain("computer off");
	crew.servers = [{ key: "ssh:box", name: "box", ok: false, conn: "unreachable", crewmates: [mate] }];
	await tick();
	flushSync();
	expect(doing()).toMatch(/^box · since .+, computer off$/);
});

test("Message on a crewmate opens the box for it on the page, ready to type in", async () => {
	const page = await render(box);
	const press = page.querySelector('[aria-label="Message Zoro"]');
	// Chromium (Windows) and the keyboard leave the focus on the button that was pressed.
	press.focus();
	press.click();
	for (let i = 0; i < 100 && !page.querySelector('input[placeholder="Message to Zoro"]'); i++) {
		await new Promise((r) => setTimeout(r, 10));
		flushSync();
	}
	const field = page.querySelector('input[placeholder="Message to Zoro"]');
	expect(field).not.toBeNull();
	expect(document.activeElement === field).toBe(true);
	press.focus();
	press.click();
	flushSync();
	expect(document.activeElement === field).toBe(true);
});

test("a working crewmate has its second line, and its chip says where it is and what it does", async () => {
	const mate = { ...zoro, running_task: { id: "t-z" } };
	const page = await render([{ key: "ssh:box", name: "box", ok: true, conn: "ok", crewmates: [mate] }]);
	expect(page.querySelector("[aria-labelledby=working-title] .line").textContent).toBe("Working");
	expect(page.querySelector(".participants .mate").title).toBe("Zoro · box · Working");
});
