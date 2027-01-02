// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import fixture from "#lib/__fixtures__/agent-mail-scene.json";
import wire from "#lib/__fixtures__/agent-mail.json";
import { inLocale } from "../../../test/locale.ts";
import { m } from "#lib/i18n/m.ts";
import type { AgentMail } from "./types.ts";
import { engineOf, heldMail, ofTab, pairs, withMail, splitName, stateOf, talks, whyWords } from "./view.ts";

const mail = fixture.mail as AgentMail[];

test("an ask and its reply are one pair, other messages stand alone", () => {
	const all = pairs(mail);
	const asked = all.find((p) => p.first.id === "m2")!;
	expect(asked.reply?.id).toBe("m3");
	expect(all.some((p) => p.first.id === "m3")).toBe(false);
	expect(all.length).toBe(mail.length - 1);
});

test("a reply whose ask is not loaded still shows", () => {
	expect(pairs(mail.filter((x) => x.id === "m3")).map((p) => p.first.id)).toEqual(["m3"]);
});

test("a conversation shows what it sent and received", () => {
	expect(ofTab(mail, "p2").map((x) => x.id)).toEqual(["m1", "m2", "m3", "m8", "m9"]);
});

// They were all stacked at the end of the chat, hours after they were sent.
test("each message stands in the turn that was running when it was sent", () => {
	const at = (x: number) => ({ ...mail[0]!, id: `x${x}`, at: x });
	const turns = [
		{ input: { id: "a", sent: { text: "one", at: 100 } } },
		{ input: { id: "b", sent: { text: "two", at: 200 } } },
		{ input: { id: "c", sent: { text: "three", at: 300 } } },
	];
	const placed = withMail(turns, [at(250), at(50), at(150)]);
	expect(placed.map((t) => t.input.marks?.map((k) => k.id))).toEqual([["x50", "x150"], ["x250"], undefined]);
	expect(withMail(turns, [at(250), at(50), at(150)])[0]!.input).toBe(placed[0]!.input);
});

test("a message the thread already says is not drawn again", () => {
	const from = { kind: "agent" as const, name: "w/omp", mail: "m2" };
	const held = heldMail(
		[{ input: { id: "mail-m1", sent: { text: "hi" } } }, { input: { id: "u1", sent: { text: "hi", from } } }],
		[{ id: "mail-m3" }],
	);
	expect([...held].sort()).toEqual(["m1", "m2", "m3"]);
});

test("a state is said in words, with why it did not arrive", () => {
	const refused = stateOf(mail.find((x) => x.id === "m5")!);
	expect(refused).toMatchObject({
		label: m.mail_state_refused(),
		why: m.mail_why_away(),
		step: -1,
	});
	expect(stateOf(mail.find((x) => x.id === "m4")!).step).toBe(1);
});

// The codes are hostd's own list, written into the wire file by its test.
test("every reason hostd sends has its sentence in both languages", async () => {
	expect(wire.whys.length).toBeGreaterThan(0);
	const said = async (tag: "en" | "pt-BR") =>
		inLocale(tag, () => wire.whys.map((code) => whyWords(code, "wt/omp")));
	const [en, pt] = [await said("en"), await said("pt-BR")];
	for (const [i, code] of wire.whys.entries()) {
		// The sentence of a code this app does not know names the code.
		expect(en[i]).not.toBe(m.mail_why_other({ code }));
		expect(pt[i]).not.toBe(en[i]);
	}
});

test("a send with no known result is neither waiting nor delivered", () => {
	expect(stateOf({ kind: "say", state: "waiting", why: "unknown", to: "wt/omp" }).label).toBe(
		m.mail_state_unknown(),
	);
});

test("a name is read as worktree, engine and computer", () => {
	expect(splitName("feat-cli/claude@linux")).toEqual({
		worktree: "feat-cli",
		agent: "claude",
		computer: "linux",
	});
	expect(engineOf("feat-cli/claude-2")).toBe("claude");
});

test("who spoke with whom counts both ways and leaves the person out", () => {
	const pair = talks(mail).find((t) => [t.a, t.b].sort().join() === "feat-cli/claude,feat-web/codex")!;
	expect(pair.count).toBe(3);
	expect(talks(mail).some((t) => t.a === "person" || t.b === "person")).toBe(false);
});

// "Ele está esperando sua permissão": who?
test("a wait for a permission names the agent that waits", () => {
	expect(stateOf({ kind: "say", state: "waiting", why: "permission", to: "wt/omp" }).why).toContain("wt/omp");
});
