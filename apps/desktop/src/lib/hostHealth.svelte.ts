/** What the local terminal host's `info` says is wrong with it (`atlas_host::care`), kept while someone shows it. */
import { listen } from "@tauri-apps/api/event";
import { hostCall } from "#lib/host.ts";
import { hostEvents } from "#lib/hostEventsApp.ts";

export interface PartOff {
	part: string;
	code: string;
}

class HostHealth {
	off = $state<PartOff[]>([]);
	unwritable = $state(false);
	#watchers = 0;
	#stop: (() => void)[] = [];

	async refresh() {
		try {
			const info = await hostCall<{ parts_off?: PartOff[]; unwritable?: object }>("info");
			this.off = info?.parts_off ?? [];
			this.unwritable = !!info?.unwritable;
		} catch {
			// An unreachable host is told by its own notice (`host://status`).
		}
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
			if (--this.#watchers === 0) for (const stop of this.#stop.splice(0)) stop();
		};
	}
}

export const hostHealth = new HostHealth();
