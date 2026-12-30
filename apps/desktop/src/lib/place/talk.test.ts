// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import type { AgentEntry, AgentMail } from "../mail/types.ts";
import { mateEntry, projectTalk } from "./talk.ts";

// The rows `agents` answers, as the wire file names them.
const names: AgentEntry[] = [
	{ name: "rui@crew-01", kind: "crewmate", engine: "claude", state: "off", computer: "crew-01" },
	{ name: "rui", kind: "crewmate", engine: "claude", state: "idle", computer: "n-mac" },
	{ name: "shop/codex", kind: "agent", engine: "codex", state: "working", tab: "p1", computer: "n-mac" },
	{ name: "blog/codex", kind: "agent", engine: "codex", state: "working", tab: "p2", computer: "n-mac" },
];
const rui = { hostKey: "ssh:me@crew-01", hostName: "crew-01", name: "Rui" };
const tabs = [{ id: "t1", pty: "p1" }];
const mail = (
	id: string,
	from: string,
	to: string,
	at: number,
	more: Partial<AgentMail> = {},
): AgentMail => ({
	id,
	from,
	to,
	at,
	kind: "say",
	text: id,
	state: "delivered",
	...more,
});

test("the crewmate of a server and the one of this computer are two addresses", () => {
	expect(mateEntry(names, rui)?.name).toBe("rui@crew-01");
	expect(mateEntry(names, { hostKey: "", hostName: "This computer", name: "Rui" })?.name).toBe("rui");
});

test("a project shows what its crewmates said to its agents and to the person, newest first", () => {
	const talk = projectTalk(
		[
			mail("asked", "rui@crew-01", "shop/codex", 1, { kind: "ask", state: "answered" }),
			mail("answer", "shop/codex", "rui@crew-01", 2, { reply_to: "asked" }),
			mail("other project", "rui@crew-01", "blog/codex", 3),
			mail("mine", "person", "rui@crew-01", 4),
			mail("between agents", "shop/codex", "blog/codex", 5),
		],
		names,
		[rui],
		tabs,
	);
	expect(talk.map((t) => t.pair.first.id)).toEqual(["mine", "asked"]);
	expect(talk[1]!.pair.reply?.id).toBe("answer");
	expect(talk[1]!.toMine).toEqual({ who: "Rui", agent: "codex" });
	expect(talk[0]!.toMine).toBeUndefined();
});
