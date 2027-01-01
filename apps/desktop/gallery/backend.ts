/** The fake Tauri backend of one page: answers from the scene, as the state says, and keeps what was asked. */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import localeState from "#lib/__fixtures__/locale-state.json";
import { transform, type State } from "./states.ts";

export const LATE_MS = 500;
export const REFUSED = "gallery: the backend refused";
/** What a chat scene does with the person's words can be refused, as hostd can. */
const WORDS = ["gallery:send", "gallery:deny", "gallery:reply"];

export interface Call {
	cmd: string;
	args: Record<string, unknown>;
	/** It takes something saved away, whatever its name says. */
	destroys?: boolean;
}

export interface Fake {
	state: State;
	calls: Call[];
	/** Answers not given yet. */
	pending: number;
	unmocked: string[];
	/** Every answer given: the words on screen that came from data. */
	answers: string;
}

/** Does this patch leave a saved list shorter? */
function shrinks(saved: unknown, patch: unknown): boolean {
	const before = (typeof saved === "function" ? saved({}) : saved) as Record<string, unknown> | undefined;
	return Object.entries((patch ?? {}) as Record<string, unknown>).some(([key, next]) => {
		const was = before?.[key];
		return Array.isArray(was) && was.length > (Array.isArray(next) ? next.length : 0);
	});
}

/** What a scene's answer throws when refusing is the point of the scene: the page gets `wire`, and it is no hole. */
export class Refusal {
	constructor(readonly wire: unknown) {}
}

export function installBackend(handlers: Record<string, unknown>, state: State, locale: string): Fake {
	const fake: Fake = {
		state,
		calls: [],
		pending: 0,
		unmocked: [],
		answers: "",
	};
	mockWindows("main");
	mockIPC(
		(cmd, payload) => {
			// What crosses IPC is JSON: a component's live `$state` must not reach the fake as itself.
			const args = JSON.parse(JSON.stringify(payload ?? {})) as Record<string, unknown>;
			// The display language and the window plumbing are how the page boots, not what the scene tests.
			if (cmd === "locale_get") return { ...localeState, locale, preference: locale };
			// A native panel or window call is something a control did, and there is nobody to answer it.
			fake.calls.push({
				cmd,
				args,
				destroys: cmd === "settings_patch" && shrinks(handlers.settings_get, args.patch),
			});
			if (WORDS.includes(cmd) && fake.state === "reject") return Promise.reject(REFUSED);
			// `gallery:` is a scene saying something happened outside itself (a command ran).
			if (cmd.startsWith("plugin:") || cmd.startsWith("gallery:")) return null;
			if (fake.state === "never") return Promise.withResolvers<never>().promise;
			// A native panel is closed by the person, never refused; the system browser opens what it is handed.
			if (fake.state === "reject" && cmd !== "pick_path" && cmd !== "open_url")
				return Promise.reject(REFUSED);
			if (!(cmd in handlers)) {
				if (!fake.unmocked.includes(cmd)) fake.unmocked.push(cmd);
				return Promise.reject(`gallery: no answer for ${cmd}`);
			}
			const h = handlers[cmd];
			const value = async () => {
				let answer: unknown = h;
				try {
					if (typeof h === "function") answer = await h(args);
				} catch (e) {
					if (e instanceof Refusal) throw e.wire;
					// A scene's answer that cannot answer is a hole in the scene, not a finding.
					fake.unmocked.push(`${cmd} (${e instanceof Error ? e.message : e})`);
					throw e;
				}
				const given = transform(fake.state, structuredClone(answer));
				fake.answers += JSON.stringify(given) ?? "";
				return given;
			};
			if (fake.state !== "late") return value();
			fake.pending++;
			const late = Promise.withResolvers<void>();
			setTimeout(late.resolve, LATE_MS);
			return late.promise.then(() => (fake.pending--, value()));
		},
		{ shouldMockEvents: true },
	);
	return fake;
}
