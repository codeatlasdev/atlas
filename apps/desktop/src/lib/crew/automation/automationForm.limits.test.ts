// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { AutomationForm } from "./automationForm.svelte.ts";

// hostd's real serializer wrote this file (crates/atlas-host/src/crew/tests/start_gate.rs, UPDATE_FIXTURES=1):
// the triggers of a crewmate as `crewmate_list` sends them, each with the limits it can carry.
const fixture = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/trigger_limits.json"), "utf8"),
);

// Incident guarded: `crewmate_triggers_set` replaces the whole automation, so an editor that rebuilds the trigger
// from the fields it has a control for takes every limit off when it saves an unrelated edit.
describe("editing an automation that has limits", () => {
	test("hands back every limit it was loaded with", () => {
		for (const trigger of fixture.triggers) {
			const form = new AutomationForm();
			form.load(trigger);
			const {
				cooldown_s = null,
				max_per_hour = null,
				max_queued = null,
				missed = null,
				quiet_ok = false,
				read_only = false,
				actions = null,
				card_timeout_minutes = null,
			} = trigger;
			expect(form.toLimits()).toEqual({
				cooldown_s,
				max_per_hour,
				max_queued,
				missed,
				quiet_ok,
				read_only,
				actions: actions === false ? false : null,
				card_timeout_minutes,
			});
		}
	});

	test("a read-only automation is shown as one and hands the flag back, and the box turns it off with false, not by leaving it out", () => {
		const daily = fixture.triggers.find((t) => t.id === "daily");
		expect(daily.read_only).toBe(true);
		const form = new AutomationForm();
		form.load(daily);
		expect(form.readOnly).toBe(true);
		expect(form.toLimits().read_only).toBe(true);
		form.readOnly = false;
		// hostd keeps what an editor does not name, so a cleared flag is sent as an explicit false.
		expect(form.toLimits().read_only).toBe(false);
	});

	test("a new automation has none, and says so", () => {
		const form = new AutomationForm();
		form.load(null);
		form.prompt = "p";
		expect(form.valid).toBe(true);
		// Explicit nulls: hostd keeps the stored limits of an automation that mentions none of them, so a
		// cleared limit has to be said.
		expect(form.toLimits()).toEqual({
			cooldown_s: null,
			max_per_hour: null,
			max_queued: null,
			missed: null,
			quiet_ok: false,
			read_only: false,
			actions: null,
			card_timeout_minutes: null,
		});
	});

	test("what the user types is sent in seconds, and what they empty is taken off", () => {
		const form = new AutomationForm();
		form.load(fixture.triggers[0]);
		form.cooldownValue = 2;
		form.cooldownUnit = "hours";
		form.maxPerHour = null;
		expect(form.toLimits().cooldown_s).toBe(7200);
		expect(form.toLimits().max_per_hour).toBeNull();
	});

	test("a cooldown the fields cannot show exactly goes back as it was unless edited", () => {
		const form = new AutomationForm();
		form.load({ ...fixture.triggers[3], cooldown_s: 90 });
		expect(form.toLimits().cooldown_s).toBe(90);
		form.load({ ...fixture.triggers[3], cooldown_s: 20 });
		expect(form.valid).toBe(true);
		expect(form.toLimits().cooldown_s).toBe(20);
		form.cooldownValue = 3;
		expect(form.toLimits().cooldown_s).toBe(180);
	});

	test("the missed-run policy goes only with a schedule or an interval, and run_once is what absent means", () => {
		const form = new AutomationForm();
		form.load(null);
		form.missed = "skip";
		form.kind = "schedule";
		expect(form.toLimits().missed).toBe("skip");
		form.kind = "github";
		expect(form.toLimits().missed).toBeNull();
		form.kind = "interval";
		form.missed = "run_once";
		expect(form.toLimits().missed).toBeNull();
	});

	test("the queued-runs limit is set, shown and cleared like the others", () => {
		const watch = fixture.triggers.find((t) => t.id === "watch");
		expect(watch.max_queued).toBe(2);
		const form = new AutomationForm();
		form.load(watch);
		expect(form.maxQueued).toBe(2);
		expect(form.toLimits().max_queued).toBe(2);
		form.maxQueued = 5;
		expect(form.toLimits().max_queued).toBe(5);
		// Emptied: sent as null, which is how hostd is told to go back to the default of the kind.
		form.maxQueued = null;
		expect(form.toLimits().max_queued).toBeNull();
		// An automation that has none shows an empty field.
		form.load(fixture.triggers.find((t) => t.id === "plain"));
		expect(form.maxQueued).toBeNull();
	});

	test("what hostd applies when the field is empty is the default shown for the kind", () => {
		const form = new AutomationForm();
		form.load(null);
		// One for the clocks and the chain; none for the kinds whose every event is its own; none for catch_up.
		const defaults = {};
		for (const kind of ["schedule", "interval", "crewmate", "github", "file", "service", "webhook"]) {
			form.kind = kind;
			defaults[kind] = form.defaultQueued;
		}
		expect(defaults).toEqual({
			schedule: 1,
			interval: 1,
			crewmate: 1,
			github: null,
			file: null,
			service: null,
			webhook: null,
		});
		form.kind = "interval";
		form.missed = "catch_up";
		expect(form.defaultQueued).toBeNull();
		// The missed-run policy means nothing for a chain, so a stale catch_up does not lift its limit.
		form.kind = "crewmate";
		expect(form.defaultQueued).toBe(1);
	});

	test("a limit that is not a whole number of at least 1 cannot be saved", () => {
		const form = new AutomationForm();
		form.load(null);
		form.prompt = "p";
		for (const bad of [0, -1, 1.5]) {
			form.maxPerHour = bad;
			expect(form.valid).toBe(false);
			form.maxPerHour = null;
			form.maxQueued = bad;
			expect(form.valid).toBe(false);
			form.maxQueued = null;
		}
		form.maxPerHour = 3;
		form.maxQueued = 1;
		expect(form.valid).toBe(true);
	});
});

// #1063: the session rule of an automation is not a limit, but an edit that does not touch it must not lose it.
describe("the session rule of an automation", () => {
	test("is loaded, handed back, and null (as the crewmate) is what an empty choice sends", () => {
		const form = new AutomationForm();
		form.load({ ...fixture.triggers[0], session: "continue" });
		expect(form.session).toBe("continue");
		expect(form.toSession()).toBe("continue");
		form.session = "";
		expect(form.toSession()).toBeNull();
		form.load(fixture.triggers[0]);
		expect(form.session).toBe("");
		expect(form.toSession()).toBeNull();
	});
});
