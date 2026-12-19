/**
 * Owns: "What's new in the Crew" of the footer menu and the one dot that says there is news. It opens the notes sheet
 * scoped to the Crew (`updates.showScopedNews`): the entries about the crew in the releases after the version last seen.
 *
 * The dot shows when a release after the last version seen has an entry about the crew (`areas` in CHANGELOG.md,
 * else the prefix and keywords `inScope` documents), or a crew server runs a newer Atlas than the last time its
 * version was seen: a desktop update with nothing for the crew leaves it dark. Opening the item clears it. What was
 * seen lives in localStorage (`crew:whats-new:seen` for this app's version, `crew:whats-new:servers` for each
 * crew server's), the way the Crew keeps `crew:seen:*`; a version never seen before is taken as seen without a dot
 * (a first run has nothing "new"), and a storage that throws (private mode) only costs the memory across restarts.
 * The releases are read when the app version moves and after each update check; offline the dot waits for the next
 * one, and the sheet says it could not load, with Retry.
 */
import { crew } from "#lib/stores/crew.svelte.ts";
import { updates } from "#lib/stores/updates.svelte.ts";
import { compareVersions, releasesWith } from "#lib/updates.ts";
import { untrack } from "svelte";
import { createSubscriber } from "svelte/reactivity";

const KEY = "crew:whats-new:seen";
const SERVERS = "crew:whats-new:servers";

function read(): string | null {
	try {
		return localStorage.getItem(KEY);
	} catch {
		return null;
	}
}

function readServers(): Record<string, string> {
	try {
		const raw: unknown = JSON.parse(localStorage.getItem(SERVERS) ?? "{}");
		if (!raw || typeof raw !== "object") return {};
		return Object.fromEntries(Object.entries(raw).filter(([, v]) => typeof v === "string"));
	} catch {
		return {};
	}
}

function write(key: string, value: string) {
	try {
		localStorage.setItem(key, value);
	} catch {
		/* storage full */
	}
}

class WhatsNew {
	#seen = $state<string | null>(read());
	#servers = $state<Record<string, string>>(readServers());
	/** Versions after `#seen` up to the running one with a crew entry, newest first. */
	#crewVersions = $state<string[]>([]);
	/** The range the releases were last read for (`seen→running`), so one range is read once. */
	#read = "";

	/**
	 * Reading `unseen` inside a component starts the two watchers below and the last such component to go stops them: nothing
	 * reads the releases while no Crew footer is on screen (a test of another screen shares this module, the app only has one).
	 */
	#watch = createSubscriber(() =>
		$effect.root(() => {
			$effect(() => {
				const running = updates.info?.app.version;
				void updates.checkedAt;
				if (running) untrack(() => void this.#syncApp(running));
			});
			$effect(() => {
				const seen = crew.servers.flatMap((s) => (s.key && s.version ? [[s.key, s.version] as const] : []));
				untrack(() => this.#syncServers(seen));
			});
		}),
	);

	/** Crew servers that run a newer Atlas than the version last seen for them. A downgrade (a rollback) is not news. */
	get #updatedServers(): { key: string; was: string }[] {
		return crew.servers.flatMap((s) => {
			const was = this.#servers[s.key];
			return s.key && s.version && was && compareVersions(s.version, was) > 0 ? [{ key: s.key, was }] : [];
		});
	}

	/** A release since the last one seen has news for the crew, or a crew server was updated. False while the version is not known. */
	get unseen(): boolean {
		this.#watch();
		return this.#crewVersions.length > 0 || this.#updatedServers.length > 0;
	}

	/** The version after which news counts for the sheet: the oldest of the app's last seen and the updated servers' old ones. */
	get since(): string | null {
		const all = [this.#seen, ...this.#updatedServers.map((s) => s.was)].filter((v): v is string => !!v);
		return all.reduce<string | null>((a, v) => (a === null || compareVersions(v, a) < 0 ? v : a), null);
	}

	async #syncApp(running: string) {
		const seen = this.#seen;
		if (seen === null) {
			this.#seen = running;
			write(KEY, running);
			return;
		}
		const range = `${seen}→${running}`;
		if (seen === running) {
			this.#crewVersions = [];
			this.#read = range;
			return;
		}
		if (range === this.#read) return;
		this.#read = range;
		try {
			const news = releasesWith(await updates.notesBetween(seen, running), "crew");
			// The version may have been opened (seen moved) while the read was under way.
			if (this.#seen === seen) this.#crewVersions = news.map((r) => r.version);
		} catch {
			this.#read = "";
		}
	}

	#syncServers(versions: (readonly [string, string])[]) {
		const fresh = versions.filter(([key]) => !(key in this.#servers));
		if (fresh.length === 0) return;
		this.#servers = { ...this.#servers, ...Object.fromEntries(fresh) };
		write(SERVERS, JSON.stringify(this.#servers));
	}

	/** Read the saved versions again (a new window, tests). */
	reload(): void {
		this.#seen = read();
		this.#servers = readServers();
		this.#crewVersions = [];
		this.#read = "";
		const running = updates.info?.app.version;
		if (running) void this.#syncApp(running);
	}

	/** Open the Crew's notes since the last version seen, and take the dot away. */
	open(): void {
		const running = updates.info?.app.version;
		updates.showScopedNews("crew", this.since ?? running ?? null);
		if (running) {
			this.#seen = running;
			write(KEY, running);
		}
		const now = Object.fromEntries(
			crew.servers.flatMap((s) => (s.key && s.version ? [[s.key, s.version]] : [])),
		);
		this.#servers = { ...this.#servers, ...now };
		write(SERVERS, JSON.stringify(this.#servers));
		this.#crewVersions = [];
	}
}

export const whatsNew = new WhatsNew();
