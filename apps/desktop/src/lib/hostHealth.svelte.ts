/** What the local terminal host's `info` says is wrong with it (`atlas_host::care`), kept while someone shows it. */
import { listen } from "@tauri-apps/api/event";
import { hostCall } from "#lib/host.ts";
import { hostEvents } from "#lib/hostEventsApp.ts";

export interface PartOff {
	part: string;
	code: string;
}

/** The host follows into the new login by itself within seconds: only one that did not is worth a word. */
const FOLLOWS_MS = 20_000;

class HostHealth {
	off = $state<PartOff[]>([]);
	unwritable = $state(false);
	/** macOS ended the login the host runs in, and the host did not follow into the new one. */
	loginEnded = $state(false);
	#late: ReturnType<typeof setTimeout> | undefined;
	#watchers = 0;
	#stop: (() => void)[] = [];

	async refresh() {
		try {
			const info = await hostCall<{ parts_off?: PartOff[]; unwritable?: object; login_ended?: boolean }>(
				"info",
			);
			this.off = info?.parts_off ?? [];
			this.unwritable = !!info?.unwritable;
			if (!info?.login_ended) this.#follows();
			else if (!this.loginEnded) this.#late ??= setTimeout(() => (this.loginEnded = true), FOLLOWS_MS);
		} catch {
			// An unreachable host is told by its own notice (`host://status`).
		}
	}

	#follows() {
		clearTimeout(this.#late);
		this.#late = undefined;
		this.loginEnded = false;
	}

	/** Keep it current until the returned function is called. */
	watch(): () => void {
		if (this.#watchers++ === 0) {
			const event = listen<{ ev?: string }>("host://event", (e) => {
				if (e.payload.ev === "hostd_health") void this.refresh();
			});
			this.#stop = [
				() => void event.then((off) => off()),
				hostEvents.onReconnected(() => void this.refresh()),
			];
		}
		void this.refresh();
		return () => {
			if (--this.#watchers > 0) return;
			for (const stop of this.#stop.splice(0)) stop();
			this.#follows();
		};
	}
}

export const hostHealth = new HostHealth();
