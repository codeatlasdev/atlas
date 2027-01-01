// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract (#642): the desktop reads permission modes from the payloads hostd's own serializer wrote
// (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::permissions), never from a hand-written mock.
import { describe, expect, test } from "bun:test";
import fx from "../../../../../testdata/crew/crew_permission_modes.json" with { type: "json" };
import { render } from "../hostMessages.ts";
import { inLocale } from "../../../test/locale.ts";
import {
	COMMENT_MAX,
	DEFAULT_POLICY,
	fromWire,
	approveArgs,
	hasApprovalRecordsCap,
	canGrantForTask,
	makeAnswer,
	modeIsAmber,
	modeLabel,
	modeLocked,
	modeOf,
	parsePolicy,
	railText,
	selectableModes,
	toWire,
} from "./permissionMode.ts";
import { normalizeCrewmate } from "./wire.ts";

describe("modeOf: the mode of a real crewmate", () => {
	test("reads hostd's `mode`", () => {
		expect(modeOf(fx.crewmate_bypass)).toBe("bypass");
		expect(modeOf(fx.crewmate_edits)).toBe("edits");
		expect(modeOf(fx.set_approval)).toBe("edits");
	});

	test("survives the store's normalisation", () => {
		expect(modeOf(normalizeCrewmate(fx.crewmate_edits))).toBe("edits");
	});

	test("a crew server that only sends the old `approval` reads auto as bypass, ask as ask", () => {
		const { mode: _a, ...old } = fx.crewmate_bypass;
		const { mode: _b, ...oldAsk } = fx.crewmate_edits;
		expect(modeOf(old)).toBe("bypass");
		expect(modeOf(oldAsk)).toBe("ask");
	});

	test("`approval` is `auto` exactly when the mode is bypass (the contract the fallback leans on)", () => {
		for (const c of [fx.crewmate_bypass, fx.crewmate_edits, fx.crewmate_unsupported, fx.set_approval])
			expect(c.approval === "auto").toBe(c.mode === "bypass");
	});

	test("`full`, which only an old crew server sends, is Bypass", () => {
		expect(modeOf({ mode: "full", approval: "auto" })).toBe("bypass");
		expect(fromWire("full")).toBe("bypass");
		expect(fromWire("auto")).toBeUndefined();
	});
});

describe("an engine hostd does not stand behind", () => {
	test("such a crewmate is fixed in bypass", () => {
		expect(modeLocked(fx.crewmate_unsupported)).toBe(true);
		expect(modeOf(fx.crewmate_unsupported)).toBe("bypass");
	});

	test("an engine that can ask, and a terminal crewmate with no engine, can be switched", () => {
		expect(modeLocked(fx.crewmate_edits)).toBe(false);
		const { approval_supported: _, ...noEngine } = fx.crewmate_edits;
		expect(modeLocked(noEngine)).toBe(false);
	});
});

describe("crew policy", () => {
	test("reads the real crew_settings reply", () => {
		expect(parsePolicy(fx.settings)).toMatchObject({ default_approval: "ask", allow_bypass: true });
		expect(parsePolicy(fx.settings_no_bypass)).toMatchObject({ allow_bypass: false });
	});

	test("a hostd from before permission modes reads as the defaults; junk never becomes a mode", () => {
		expect(parsePolicy({})).toEqual(DEFAULT_POLICY);
		expect(parsePolicy({ default_approval: "auto", allow_bypass: "yes" })).toEqual(DEFAULT_POLICY);
	});

	test("Bypass is offered only while the crew allows it", () => {
		expect(selectableModes(parsePolicy({ allow_bypass: true }))).toEqual(["ask", "edits", "bypass"]);
		expect(selectableModes(parsePolicy({ allow_bypass: false }))).toEqual(["ask", "edits"]);
	});
});

// A server up to 1.5.0-alpha.33 has `full` beside `bypass`, and only its `full` never asks.
describe("the mode sent to a crew server", () => {
	const answer = { default_approval: "full", allow_bypass: true };

	test("an old server that allows Full bypass gets `full` for Bypass", () => {
		const policy = parsePolicy({ ...answer, allow_full_bypass: true });
		expect(policy.default_approval).toBe("bypass");
		expect(toWire("bypass", policy)).toBe("full");
		expect([toWire("ask", policy), toWire("edits", policy)]).toEqual(["ask", "edits"]);
	});

	test("an old server that does not allow it gets `bypass`", () => {
		expect(toWire("bypass", parsePolicy({ ...answer, allow_full_bypass: false }))).toBe("bypass");
	});

	test("a new server gets `bypass`", () => {
		expect(toWire("bypass", parsePolicy(answer))).toBe("bypass");
	});
});

describe("colour", () => {
	test("Bypass is amber and the others are neutral", () => {
		expect(["ask", "edits", "bypass"].filter(modeIsAmber)).toEqual(["bypass"]);
	});

	test("every mode has a label in both languages", async () => {
		expect(["ask", "edits", "bypass"].map(modeLabel)).toEqual([
			"Asks before acting",
			"Edits without asking",
			"Bypass",
		]);
		expect(await inLocale("pt-BR", () => ["ask", "edits", "bypass"].map(modeLabel))).toEqual([
			"Pergunta antes de agir",
			"Edita sem perguntar",
			"Bypass",
		]);
	});
});

describe("a prompt held by a rail", () => {
	test("the real pending approval names its rail and offers no task grant", () => {
		expect(fx.pending_approval.rail).toBe("protected_path");
		expect(canGrantForTask(fx.pending_approval)).toBe(false);
		expect(railText(fx.pending_approval.rail)).toContain("protected");
		expect(railText("no_auto")).toContain("GitHub");
	});

	test("an ordinary prompt can be allowed for the task", () => {
		const { rail: _, ...plain } = fx.pending_approval;
		expect(canGrantForTask(plain)).toBe(true);
	});
});

describe("answers", () => {
	test("Allow once is the default and carries no comment when the note is blank", () => {
		const a = makeAnswer(true, "once", "   ");
		expect(a).toEqual({ allow: true, scope: "once" });
		expect(approveArgs("p", "r", a, true)).toEqual({ pane: "p", req: "r", allow: true, scope: "once" });
	});

	test("an answer carries the hash of the call it was shown, and none when the server sent none", () => {
		const a = makeAnswer(true, "once", "", "0123456789abcdef0123456789abcdef");
		expect(approveArgs("p", "r", a, true)).toEqual({
			pane: "p",
			req: "r",
			allow: true,
			scope: "once",
			action_hash: "0123456789abcdef0123456789abcdef",
		});
		expect(approveArgs("p", "r", makeAnswer(true, "once", "", undefined), true)).not.toHaveProperty(
			"action_hash",
		);
	});

	test("the hash goes along only to a server that reports the approval_records capability", () => {
		const a = makeAnswer(true, "once", "", "0123456789abcdef0123456789abcdef");
		expect(approveArgs("p", "r", a, false)).not.toHaveProperty("action_hash");
		expect(approveArgs("p", "r", a, true)).toHaveProperty("action_hash");
		expect(hasApprovalRecordsCap(["crew", "approval_records"])).toBe(true);
		expect(hasApprovalRecordsCap(["crew", "crew_policy"])).toBe(false);
		expect(hasApprovalRecordsCap(undefined)).toBe(false);
	});

	test("an Allow carries the digest of the input that was shown, a Deny never does", () => {
		const sha = "ab".repeat(32);
		expect(approveArgs("p", "r", makeAnswer(true, "once", "", undefined, sha), true)).toMatchObject({
			input_sha256: sha,
		});
		expect(makeAnswer(false, "once", "", undefined, sha)).not.toHaveProperty("inputSha256");
		expect(approveArgs("p", "r", makeAnswer(true, "once", ""), true)).not.toHaveProperty("input_sha256");
	});

	test("Allow for this task keeps the scope and the trimmed note", () => {
		expect(approveArgs("p", "r", makeAnswer(true, "task", "  only in src  "), true)).toEqual({
			pane: "p",
			req: "r",
			allow: true,
			scope: "task",
			comment: "only in src",
		});
	});

	test("a deny never asks for a task grant, and its note reaches the agent", () => {
		expect(makeAnswer(false, "task", "use a branch")).toEqual({
			allow: false,
			scope: "once",
			comment: "use a branch",
		});
	});

	test("a note longer than hostd takes is cut, not refused", () => {
		expect(makeAnswer(false, "once", "x".repeat(COMMENT_MAX + 50)).comment).toHaveLength(COMMENT_MAX);
	});
});

describe("coded refusals", () => {
	test("the real refusal reads in the catalog (not the English message) in pt-BR", async () => {
		expect(render(fx.refusal.code, fx.refusal.args)).toBeTruthy();
		const pt = await inLocale("pt-BR", () => render(fx.refusal.code, fx.refusal.args));
		expect(pt).not.toBe(fx.refusal.message);
		expect(pt).toBeTruthy();
	});
});
