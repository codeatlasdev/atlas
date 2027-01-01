// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import fixture from "#lib/__fixtures__/agent-mail-scene.json";
import wire from "#lib/__fixtures__/agent-mail.json";
import { inLocale } from "../../../test/locale.ts";
import { m } from "#lib/i18n/m.ts";
import type { AgentMail } from "./types.ts";
import { engineOf, ofTab, pairs, placePairs, splitName, stateOf, talks, whyWords } from "./view.ts";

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

test("a message sits after the turn that was running when it was sent", () => {
	const at = (x: number) => ({ first: { ...mail[0]!, id: `x${x}`, at: x } });
	const placed = placePairs(
		[
			{ id: "a", startedAt: 100 },
			{ id: "b", startedAt: 200 },
		],
		[at(50), at(150), at(250)],
	);
	expect(placed.before.get("a")?.map((p) => p.first.id)).toEqual(["x50"]);
	expect(placed.after.get("a")?.map((p) => p.first.id)).toEqual(["x150"]);
	expect(placed.after.get("b")?.map((p) => p.first.id)).toEqual(["x250"]);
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
	const said = async (tag: "en" | "pt-BR") => inLocale(tag, () => wire.whys.map(whyWords));
	const [en, pt] = [await said("en"), await said("pt-BR")];
	for (const [i, code] of wire.whys.entries()) {
		// The sentence of a code this app does not know names the code.
		expect(en[i]).not.toBe(m.mail_why_other({ code }));
		expect(pt[i]).not.toBe(en[i]);
	}
});

test("a send with no known result is neither waiting nor delivered", () => {
	expect(stateOf({ kind: "say", state: "waiting", why: "unknown" }).label).toBe(m.mail_state_unknown());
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
