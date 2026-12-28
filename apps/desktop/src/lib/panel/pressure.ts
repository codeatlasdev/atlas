import { m } from "#lib/i18n/m.ts";
import { bytes } from "./machine.ts";

/**
 * Memory pressure (#1463): what `atlas hostd` says when a stretch of it starts and ends
 * (`__fixtures__/machine_pressure.json`), and what the Machine drawer reads about who is using the computer
 * (`__fixtures__/machine-why.json`, the `machine_why` command).
 */
export interface PressureCause {
	name: string;
	project: string | null;
	/** Null: nothing Atlas recorded (outside Atlas, or Atlas itself). */
	session: string | null;
	mem: number;
}

export type PressureEvent =
	| { ev: "machine_pressure"; state: "started"; cause: PressureCause | null }
	| { ev: "machine_pressure"; state: "over" };

export type StopTarget =
	{ kind: "terminal"; pty: string } | { kind: "service"; project_id: string; service: string };

export type OwnerKind = "agent" | "service" | "atlas" | "app";

export interface OwnerUse {
	kind: OwnerKind;
	name: string;
	project: string | null;
	/** Atlas did not start it. */
	outside: boolean;
	/** The owner or project is a guess. */
	suspected: boolean;
	mem: number;
	cpu: number;
	/** Set only for what Atlas started and can stop. */
	stop: StopTarget | null;
}

export interface WhyReport {
	short: "memory" | "load" | null;
	/** At the heavy queue's limit and not yet overloaded. */
	busy: boolean;
	/** The load the verdict is judged on (the lower of the 1 and 5-minute ones), null when the system says none. */
	load: number | null;
	cores: number;
	/** False when the system says neither how pressed it is nor how much memory is free. */
	known: boolean;
	/** Heaviest memory first. */
	owners: OwnerUse[];
}

export function causeText(cause: PressureCause | null): string {
	if (!cause) return m.panel_pressure_note_unknown();
	const mem = bytes(cause.mem);
	return cause.project
		? m.panel_pressure_note_cause({ name: cause.name, project: cause.project, mem })
		: m.panel_pressure_note_cause_alone({ name: cause.name, mem });
}

export interface PressureSettings {
	enabled: boolean;
	sound: boolean;
	suppressWhenFocused: boolean;
	/** "Warn me before the computer freezes". */
	pressure: boolean;
}

export interface Warning {
	title: string;
	body: string;
	sound: boolean;
	/** A system banner too: the person is not looking at Atlas, or asked to be told anyway. */
	banner: boolean;
}

/**
 * What to say for one event, null for nothing. `warned` is whether the start was said: an end nobody heard the
 * start of is not news.
 */
export function pressureWarning(
	e: PressureEvent,
	s: PressureSettings,
	at: { focused: boolean; warned: boolean },
): Warning | null {
	if (!s.enabled || !s.pressure) return null;
	const banner = !at.focused || !s.suppressWhenFocused;
	if (e.state === "started")
		return { title: m.panel_pressure_note_title(), body: causeText(e.cause), sound: s.sound, banner };
	return at.warned ? { title: m.panel_pressure_note_over(), body: "", sound: false, banner } : null;
}
