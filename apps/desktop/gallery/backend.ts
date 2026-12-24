/** The fake Tauri backend of one page: answers from the scene, as the state says, and keeps what was asked. */
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import localeState from "#lib/__fixtures__/locale-state.json";
import { transform, type State } from "./states.ts";

export const LATE_MS = 500;
export const REFUSED = "gallery: the backend refused";

export interface Call {
	cmd: string;
	args: Record<string, unknown>;
}

export interface Fake {
	state: State;
	calls: Call[];
	/** Answers not given yet. */
	pending: number;
	unmocked: string[];
}

export function installBackend(handlers: Record<string, unknown>, state: State, locale: string): Fake {
	const fake: Fake = {
		state,
		calls: [],
		pending: 0,
		unmocked: [],
	};
	mockWindows("main");
	mockIPC(
		(cmd, payload) => {
			// What crosses IPC is JSON: a component's live `$state` must not reach the fake as itself.
			const args = JSON.parse(JSON.stringify(payload ?? {})) as Record<string, unknown>;
			// The display language and the window plumbing are how the page boots, not what the scene tests.
			if (cmd === "locale_get") return { ...localeState, locale, preference: locale };
			// A native panel or window call is something a control did, and there is nobody to answer it.
			fake.calls.push({ cmd, args });
			// `gallery:` is a scene saying something happened outside itself (a command ran).
			if (cmd.startsWith("plugin:") || cmd.startsWith("gallery:")) return null;
			if (fake.state === "never") return Promise.withResolvers<never>().promise;
			if (fake.state === "reject") return Promise.reject(REFUSED);
			if (!(cmd in handlers)) {
				if (!fake.unmocked.includes(cmd)) fake.unmocked.push(cmd);
				return Promise.reject(`gallery: no answer for ${cmd}`);
			}
			const h = handlers[cmd];
			const value = () => transform(fake.state, structuredClone(typeof h === "function" ? h(args) : h));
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
