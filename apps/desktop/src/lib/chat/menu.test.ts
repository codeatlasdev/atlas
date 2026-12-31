// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import menus from "#lib/__fixtures__/chat-commands.json";
import { grouped, isPoint, ownIn, painted, rate, rowsFor, wordAt, written } from "./menu.ts";

/** What hostd answers for omp, and a skill of the project. */
const commands = [
	...menus.omp.commands.filter((c) => !["green", "init"].includes(c.name)),
	{
		name: "real-tests",
		kind: "skill",
		description: "Writing, fixing, or reviewing tests",
		from: "project",
		midway: true,
	},
];
const own = [
	{ name: "new", aliases: ["clear"], description: "A new chat here", run() {} },
	{ name: "sessions", aliases: ["resume"], description: "Another session", run() {} },
	{ name: "model", description: "Change the model", run() {} },
];
const files = ["src/cart.ts", "src/cart.test.ts", "README.md", "docs/a b.md"];
const offer = { commands, own, files, used: ["real-tests", "gone", "compact"] };
const ask = (text, cursor = text.length) => {
	const word = wordAt(text, cursor);
	return word && rowsFor(word, offer).map((r) => r.label);
};

test("a slash alone shows everything there is, in sections: used lately, Atlas, the engine, skills, prompts", () => {
	const groups = grouped(rowsFor(wordAt("/", 1), offer), false);
	expect(groups.map((g) => [g.section, g.rows.map((r) => r.label)])).toEqual([
		["recent", ["/real-tests", "/compact"]],
		["atlas", ["/new", "/sessions", "/model"]],
		// `model` is Atlas's: the same word does the same in every engine.
		["command", ["/compact", "/mcp"]],
		["skill", ["/bun", "/real-tests"]],
		["prompt", ["/atlas:diagnose"]],
	]);
});

test("what is typed finds a command by its name, another name, a part of it or what it is for", () => {
	expect(ask("/co")[0]).toBe("/compact");
	expect(ask("/clear")).toEqual(["/new"]);
	expect(ask("/tests")[0]).toBe("/real-tests");
	expect(ask("/diag")).toEqual(["/atlas:diagnose"]);
	expect(ask("/unhealthy")).toEqual(["/atlas:diagnose"]);
	expect(ask("/zzz")).toEqual([]);
});

test("the whole name comes before a longer one that begins with it", () => {
	const of = (label) => rate({ label }, "run");
	expect(of("/run")).toBeGreaterThan(of("/run-skill-generator"));
	expect(of("/run-skill-generator")).toBeGreaterThan(of("/dry-run"));
	expect(of("/dry-run")).toBeGreaterThan(of("/truncate-run"));
});

test("in the middle of a message only what the engine takes there, and a path asks for nothing", () => {
	// The one used lately is on top too, as everywhere.
	expect(ask("fix it with /")).toEqual(["/real-tests", "/bun", "/real-tests"]);
	expect(ask("fix it with /bu")).toEqual(["/bun"]);
	expect(ask("look in /etc/ho")).toBeUndefined();
	expect(ask("and/or")).toBeUndefined();
	expect(ask("mail me@home")).toBeUndefined();
});

test("after a command its first arguments, until one is written", () => {
	expect(ask("/mcp ").length).toBeGreaterThan(3);
	expect(ask("/mcp li")).toEqual(["list"]);
	expect(ask("/mcp list")).toEqual([]);
	expect(ask("/compact the cart")).toBeUndefined();
});

test("@ shows files, the best name first", () => {
	expect(ask("@")).toEqual(files);
	expect(ask("see @cart")).toEqual(["src/cart.ts", "src/cart.test.ts"]);
});

test("the taken word goes where the cursor is, and what is around it stays", () => {
	const text = "see @ca and tell me";
	const word = wordAt(text, 7);
	expect(written(text, word, "@src/cart.ts ")).toEqual({ text: "see @src/cart.ts and tell me", cursor: 17 });
	expect(written("/co", wordAt("/co", 3), "/compact ")).toEqual({ text: "/compact ", cursor: 9 });
	expect(written("/coXX", wordAt("/coXX", 3), "/compact ")).toEqual({ text: "/compact ", cursor: 9 });
});

test("the box marks what will be taken as a command, a skill or a file, and says what a command waits for", () => {
	const isFile = (p) => files.includes(p);
	const paint = (text) => painted(text, commands, own, isFile);
	const tokens = (text) =>
		paint(text)
			.runs.filter((r) => r.token)
			.map((r) => r.text);
	expect(tokens("/compact and /mcp")).toEqual(["/compact"]);
	expect(tokens("use /bun, not /bunny, in @src/cart.ts (and @nothing)")).toEqual(["/bun", "@src/cart.ts"]);
	expect(tokens("/clear")).toEqual(["/clear"]);
	for (const text of ["/compact and /mcp", "use /bun, in\n@src/cart.ts.", "  /bun x"])
		expect(
			paint(text)
				.runs.map((r) => r.text)
				.join(""),
		).toBe(text);
	expect(paint("/compact ").hint).toContain("[focus]");
	expect(paint("/compact now").hint).toBeUndefined();
	expect(paint("/compact").hint).toBeUndefined();
});

test("a command of Atlas that takes words is written for them to follow, and is whole with or without them", () => {
	const asked = [];
	const btw = {
		name: "btw",
		aliases: ["side"],
		description: "On the side",
		hint: "[question]",
		run: (w) => asked.push(w),
	};
	const all = [...own, btw];
	const [row] = rowsFor(wordAt("/bt", 3), { ...offer, own: all });
	expect([row.label, row.put, row.run]).toEqual(["/btw", "/btw ", undefined]);
	expect(painted("/btw ", commands, all, () => false).hint).toBe("[question]");
	expect(ownIn("/btw why a\nfloat? ", all)).toEqual({ own: btw, words: "why a\nfloat?" });
	expect(ownIn("/side", all)?.words).toBe("");
	// Words after one that takes none are a message, as are words before it.
	expect(ownIn("/new cart page", all)).toBeUndefined();
	expect(ownIn("see /btw why?", all)).toBeUndefined();
	expect(ownIn("/new ", all)?.own.name).toBe("new");
});

const points = [
	{ section: "change", label: "@changes", mark: "@changes", detail: "What is not committed: 2 files" },
	{
		section: "session",
		label: "Fix the cart total",
		mark: "@session:fix-the-cart-total-de6f7650",
		agent: "codex",
	},
	{ section: "service", label: "web", mark: "@.logs/web.log" },
	{ section: "server", label: "atlas", mark: "@mcp:atlas", detail: "31 tools" },
	{ section: "server", label: "figma", mark: "@mcp:figma", off: "Sign in first" },
];
const at = (text) => rowsFor(wordAt(text, text.length), { ...offer, points });

test("@ alone shows everything to point at: the changes, some files, conversations, logs and servers", () => {
	const groups = grouped(at("see @"), false).map((g) => [g.section, g.rows.map((r) => r.label)]);
	expect(groups).toEqual([
		["change", ["@changes"]],
		["file", ["src/cart.ts", "src/cart.test.ts", "README.md", "docs/a b.md"]],
		["session", ["Fix the cart total"]],
		["service", ["web"]],
		["server", ["atlas", "figma"]],
	]);
});

test("@ finds a conversation by its title, a server by its name or its mark, and a file ahead of a weak answer", () => {
	expect(at("@cart").map((r) => r.label)).toEqual(["Fix the cart total", "src/cart.ts", "src/cart.test.ts"]);
	expect(at("@mcp:").map((r) => r.label)).toEqual(["atlas", "figma"]);
	expect(at("@fig")[0]).toMatchObject({ put: "@mcp:figma ", off: "Sign in first" });
	expect(at("@changes")[0].put).toBe("@changes ");
	const twice = rowsFor(wordAt("@mcp", 4), { ...offer, points: [...points, ...points] });
	expect(new Set(twice.map((r) => r.id)).size).toBe(twice.length);
});

test("the box marks what hostd will know, also a conversation that is not listed any more", () => {
	const known = (name) => isPoint(name, points);
	expect(["changes", "mcp:atlas", "session:gone-1234abcd"].map(known)).toEqual([true, true, true]);
	expect(["change", "mcp:other", "session:x"].map(known)).toEqual([false, false, false]);
	// A place with nothing but files (a crew chat) marks none of them.
	expect(isPoint("changes", [])).toBe(false);
	expect(isPoint("session:gone-1234abcd", [])).toBe(false);
});
