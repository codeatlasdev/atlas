// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The trust card: what runs is explained once per kind, with every command under it.
import { expect, test } from "bun:test";
import { flushSync, mount, unmount } from "svelte";
import TrustCard from "./TrustCard.svelte";

test("several runs of a kind share one explanation, and each shows its command", () => {
	const target = document.createElement("div");
	document.body.append(target);
	const runs = [
		{ kind: "mcp", name: "linear", command: "npx linear" },
		{ kind: "hook", name: "PreToolUse", command: "./guard.sh" },
		{ kind: "mcp", name: "db", command: "./db-mcp" },
	];
	const card = mount(TrustCard, { target, props: { trust: { folder: "/p", runs } } });
	flushSync();
	const groups = [...target.querySelectorAll(".groups section")];
	expect(groups.map((g) => g.querySelector("h4").textContent)).toEqual(["MCP server", "Hook"]);
	expect([...groups[0].querySelectorAll("code")].map((c) => c.textContent)).toEqual([
		"npx linear",
		"./db-mcp",
	]);
	expect(groups[0].textContent).toContain("Programs that give the agent more tools.");
	unmount(card);
	target.remove();
});
