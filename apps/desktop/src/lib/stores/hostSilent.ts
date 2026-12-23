/**
 * Which terminal hosts are not answering (`host://silent` of the shell, `host.rs`). Loaded on demand by the screens
 * that say so or retry: nothing polls, the shell keeps one request waiting and says when it is answered.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { m } from "#lib/i18n/m.ts";

/** What a screen says while its host is silent. Call it in the template: it follows the language. */
const note = () => m.git_commit_host_silent();

/** Whether `host` is silent right now. */
export const isHostSilent = (host: string): Promise<boolean> =>
	invoke<string[] | null>("host_silent").then(
		(hosts) => !!hosts?.includes(host),
		() => false,
	);

/** `cb` with what to say while `host` is silent (else nothing), now and on every change; returns the stop. */
export function watchHostSilent(host: string, cb: (silent?: () => string) => void): () => void {
	let stopped = false;
	let heard = false;
	const say = (hosts: string[] | null) => {
		if (!stopped) cb(hosts?.includes(host) ? note : undefined);
	};
	const off = listen<string[]>("host://silent", (e) => {
		heard = true;
		say(e.payload);
	});
	// Asked after listening: an event in between is newer than this answer.
	void off
		.then(() => invoke<string[]>("host_silent"))
		.then((hosts) => {
			if (!heard) say(hosts);
		})
		.catch(() => {});
	return () => {
		stopped = true;
		void off.then((u) => u());
	};
}

/** `retry` once, as soon as `host` answers (at once when it already does); returns the cancel. */
export function whenHostAnswers(host: string, retry: () => void): () => void {
	let done = false;
	const stop = watchHostSilent(host, (silent) => {
		if (silent || done) return;
		done = true;
		queueMicrotask(() => {
			stop();
			retry();
		});
	});
	return () => {
		done = true;
		stop();
	};
}
