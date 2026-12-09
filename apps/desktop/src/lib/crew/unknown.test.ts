// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../testdata/crew/crew_unknown_values.json" with { type: "json" };
import { actionLabel } from "./board/boardText.ts";
import { boardColumns } from "./board.ts";
import { describeTrigger } from "./automations.ts";
import { cardView } from "./chat/taskView.ts";
import { parseCrewList } from "./pause.ts";
import { upsertTrigger, withTriggerEnabled, withoutTrigger } from "./settings/triggers.ts";
import { normalizeTask } from "./wire.ts";

// #680: a crew server newer than this desktop sends values it has never seen. The fixture is what hostd serializes
// (crates/atlas-host/src/crew/tests/unknown_values.rs), with one value of each set replaced by "from_the_future".
// Every one of them must render as "Update Atlas to see this" and none may throw or vanish.
const NEUTRAL = "Update Atlas to see this";
const task = (id) => normalizeTask(fixture.tasks.tasks.find((t) => t.id === id));
const list = parseCrewList(fixture.list);
const automated = list.crewmates.find((c) => c.id === "crewmate-automated");

describe("a crewmate state the desktop does not know", () => {
	test("the list loads and the crewmate is neutral, the known ones are untouched", () => {
		expect(list.crewmates.map((c) => [c.id, c.state])).toEqual([
			["crewmate-automated", "idle"],
			["crewmate-newer", "unknown"],
		]);
	});
});

describe("a task state the desktop does not know", () => {
	test("normalizing keeps the task and marks its state neutral; known tasks are untouched", () => {
		expect(task("task-state").state).toBe("unknown");
		expect(task("task-state").prompt).toBe("prompt of task-state");
		expect(task("task-done").state).toBe("done");
	});

	test("the board shows the task in a column, with the neutral line, instead of dropping it", () => {
		const newer = list.crewmates[1];
		const entries = fixture.tasks.tasks.map((t) => ({
			hostKey: "",
			crewmate: newer,
			task: normalizeTask(t),
		}));
		const needsYou = boardColumns(entries, 1_700_000_100_000).find((c) => c.id === "needs_you");
		const card = needsYou.cards.find((c) => c.task.id === "task-state");
		expect(card).toBeDefined();
		expect(actionLabel(card)).toBe(NEUTRAL);
	});
});

describe("a card kind the desktop does not know", () => {
	test("the task keeps its card as neutral and the thread shows it live", () => {
		const t = task("task-card");
		expect(t.state).toBe("waiting_action");
		expect(t.action.kind).toBe("unknown");
		expect(cardView(t, {}).live).toBe(true);
		expect(actionLabel({ task: t, crewmate: list.crewmates[0] })).toBe(NEUTRAL);
	});

	test("a known card is passed through untouched", () => {
		const raw = fixture.tasks.tasks.find((t) => t.id === "task-add-trigger");
		expect(normalizeTask(raw).action).toEqual(raw.action);
	});
});

describe("a trigger kind the desktop does not know", () => {
	test("it is described as neutral wherever a trigger is described, also inside an add_trigger card", () => {
		const unknown = automated.triggers.find((t) => t.id === "t-future");
		expect(describeTrigger(unknown.kind)).toBe(NEUTRAL);
		expect(describeTrigger(task("task-add-trigger").action.trigger)).toBe(NEUTRAL);
		expect(describeTrigger(automated.triggers[0].kind)).not.toBe(NEUTRAL);
	});

	// Saving a list sends crewmate.triggers back whole: an old client must never drop or rewrite what it cannot edit.
	test("every edit of the list sends the unknown trigger back byte for byte", () => {
		const original = fixture.list.crewmates.find((c) => c.id === "crewmate-automated").triggers;
		const unknown = JSON.stringify(original[1]);
		const sent = (l) => JSON.stringify(l.find((t) => t.id === "t-future"));
		const edited = { ...automated.triggers[0], prompt: "Changed" };
		expect(sent(automated.triggers)).toBe(unknown);
		expect(sent(upsertTrigger(automated.triggers, edited))).toBe(unknown);
		expect(sent(withTriggerEnabled(automated.triggers, "t-sched", false))).toBe(unknown);
		expect(sent(withoutTrigger(automated.triggers, "t-sched"))).toBe(unknown);
		expect(sent(upsertTrigger(automated.triggers, { ...edited, id: "t-new" }))).toBe(unknown);
	});
});

describe("a GitHub event or origin kind the desktop does not know", () => {
	test("the event is described as neutral next to the events it knows, and the list is kept whole", () => {
		const gh = automated.triggers.find((t) => t.id === "t-gh");
		expect(gh.kind.events).toEqual(["mention", "from_the_future"]);
		const text = describeTrigger(gh.kind);
		expect(text).toContain(NEUTRAL);
		expect(text).toContain("o/r");
	});

	test("a task from an origin kind it does not know loads with the origin intact", () => {
		const t = task("task-origin");
		expect(t.state).toBe("running");
		expect(t.origin.kind).toBe("from_the_future");
		expect(t.origin.repo).toBe("o/r");
	});
});
