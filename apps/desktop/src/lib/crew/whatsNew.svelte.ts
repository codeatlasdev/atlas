/**
 * Owns: "What's new in the Crew" of the footer menu and the one dot that says there is news. The item opens the page
 * (`CrewNews.svelte`): the headlines of the Crew in the versions after the last one seen, each with what to try and, where
 * a screen exists, **Show me**. The page and the dot read the news bundled with this build (`news.ts`), so they work with
 * no network.
 *
 * The dot shows when a version after the last one seen has a headline to try, or a crew server runs a newer Atlas than the
 * last time its version was seen (a desktop update with nothing for the crew leaves it dark). Opening the item clears it.
 * What was seen lives in localStorage (`crew:whats-new:seen` for this app's version, `crew:whats-new:servers` for each
 * crew server's), the way the Crew keeps `crew:seen:*`; a version never seen before is taken as seen without a dot (a
 * first run has nothing "new"), and a storage that throws (private mode) only costs the memory across restarts.
 * Every change of those versions, not only the headlines, is one button away: the sheet of the Crew's release notes
 * (`updates.showScopedNews`), which does read the network.
 */
import { crew } from "#lib/stores/crew.svelte.ts";
import { updates } from "#lib/stores/updates.svelte.ts";
import {
	latestNews,
	loadNews,
	newsSince,
	unreleasedNews,
	type NewsData,
	type NewsRelease,
} from "#lib/crew/news.ts";
import { compareVersions } from "#lib/updates.ts";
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

/** What the open page shows, fixed when it opened: clearing the dot must not empty the page under the reader. */
export interface NewsView {
	/** The versions to try, newest first: the ones after the last seen. Empty when nothing is new. */
	releases: NewsRelease[];
	/** "You're up to date": the page says so and shows `latest`, the newest release with something to try. */
	upToDate: boolean;
	latest: NewsRelease | null;
	/** A development build's own next-release page (what [Unreleased] will say), when the build has one. */
	next: NewsRelease | null;
	/** The version after which news counted: the page says "since", and the full notes open from it. */
	since: string | null;
}

class WhatsNew {
	#seen = $state<string | null>(read());
	#servers = $state<Record<string, string>>(readServers());
	/** The news bundled with this build, read once the first time something asks for it. */
	#news = $state<NewsData | null>(null);
	#loading: Promise<NewsData> | null = null;

	/** The page is open (`CrewNews.svelte`, mounted by the app layout on first use). */
	pageOpen = $state(false);
	view = $state<NewsView | null>(null);

	/**
	 * Reading `unseen` inside a component starts the two watchers below and the last such component to go stops them: nothing
	 * reads the news while no Crew footer is on screen (a test of another screen shares this module, the app only has one).
	 */
	#watch = createSubscriber(() =>
		$effect.root(() => {
			$effect(() => {
				const running = updates.info?.app.version;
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

	/** A version since the last one seen has a headline to try, or a crew server was updated. False while the version is not known. */
	get unseen(): boolean {
		this.#watch();
		const running = updates.info?.app.version;
		const fresh = this.#news && running ? newsSince(this.#news, this.#seen, running).length > 0 : false;
		return fresh || this.#updatedServers.length > 0;
	}

	/** The version after which news counts: the oldest of the app's last seen and the updated servers' old ones. */
	get since(): string | null {
		const all = [this.#seen, ...this.#updatedServers.map((s) => s.was)].filter((v): v is string => !!v);
		return all.reduce<string | null>((a, v) => (a === null || compareVersions(v, a) < 0 ? v : a), null);
	}

	#load(): Promise<NewsData> {
		return (this.#loading ??= loadNews().then(
			(d) => (this.#news = d),
			(e) => {
				this.#loading = null;
				throw e;
			},
		));
	}

	async #syncApp(running: string) {
		if (this.#seen === null) {
			this.#seen = running;
			write(KEY, running);
			return;
		}
		// The news ships inside the app: this reads a local chunk, never the network.
		await this.#load().catch(() => {});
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
		this.pageOpen = false;
		this.view = null;
		const running = updates.info?.app.version;
		if (running) void this.#syncApp(running);
	}

	/** Open the page on the news since the last version seen, and take the dot away. */
	async open(): Promise<void> {
		const running = updates.info?.app.version ?? null;
		const data = await this.#load().catch((): NewsData => ({ releases: [] }));
		const since = this.since ?? running;
		const releases = running ? newsSince(data, since, running) : [];
		this.view = {
			releases,
			upToDate: releases.length === 0,
			latest: releases.length === 0 && running ? latestNews(data, running) : null,
			next: unreleasedNews(data),
			since,
		};
		this.pageOpen = true;
		if (running) {
			this.#seen = running;
			write(KEY, running);
		}
		const now = Object.fromEntries(
			crew.servers.flatMap((s) => (s.key && s.version ? [[s.key, s.version]] : [])),
		);
		this.#servers = { ...this.#servers, ...now };
		write(SERVERS, JSON.stringify(this.#servers));
	}

	close(): void {
		this.pageOpen = false;
	}

	/** Leave the page for the sheet with every change of the Crew since the version the page counted from (the network is read there). */
	openFullNotes(): void {
		const since = this.view?.since ?? updates.info?.app.version ?? null;
		this.pageOpen = false;
		updates.showScopedNews("crew", since);
	}
}

export const whatsNew = new WhatsNew();
