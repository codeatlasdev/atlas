/**
 * The data of "What's new in the Crew" and the rules over it, pure (no Svelte, no IPC). The data is built from the Crew
 * headlines of CHANGELOG.md that carry a `Try:` line (`scripts/crew-news-data.ts`, which also holds the format and the release
 * check) and the `crew_news` catalog (English and pt-BR of every line), and shipped inside the app as `news.gen.json`
 * (generated with the display-language compile, never committed): it needs no network, so the page and its dot work offline.
 *
 * i18n-keys: crew_news_*
 * (the lines are read from the generated data, not through `m`; the catalog holds them so `bun run i18n:check` holds the pt-BR)
 */
import { compareVersions } from "#lib/updates.ts";

export type Line = { en: string; "pt-BR": string };

export interface NewsItem {
	id: string;
	title: Line;
	try: Line;
	/** The screen **Show me** opens (a `SHOW` id of `scripts/crew-news-data.ts`). */
	show?: string;
}

export interface NewsRelease {
	/** A version, or "unreleased" (development builds only: what the next release will say). */
	version: string;
	date: string;
	entries: NewsItem[];
}

export interface NewsData {
	releases: NewsRelease[];
}

/** The news bundled with this build. A lazy chunk: the startup does not carry it. */
export const loadNews = (): Promise<NewsData> => import("./news.gen.json").then((m) => m.default as NewsData);

/** What a line reads in `locale`: pt-BR when it is Portuguese, English otherwise (an unknown tag follows English). */
export const lineIn = (line: Line, locale: string): string => (locale === "pt-BR" ? line["pt-BR"] : line.en);

/**
 * The releases after `seen` up to `running` that have a headline to try, newest first: a skipped version (two updates at
 * once) is listed with the one after it. A first run (`seen` null) has nothing new. A version the build does not know
 * (a development build's "unreleased", or one newer than this app) is not in the range.
 */
export function newsSince(data: NewsData, seen: string | null, running: string): NewsRelease[] {
	if (seen === null) return [];
	return data.releases
		.filter(
			(r) =>
				/^\d/.test(r.version) &&
				compareVersions(r.version, seen) > 0 &&
				compareVersions(r.version, running) <= 0,
		)
		.filter((r) => r.entries.length > 0)
		.sort((a, b) => compareVersions(b.version, a.version));
}

/** The newest release at or before `running` that has a headline, for "You're up to date" to show; null when there is none. */
export function latestNews(data: NewsData, running: string): NewsRelease | null {
	const known = data.releases.filter(
		(r) => /^\d/.test(r.version) && compareVersions(r.version, running) <= 0 && r.entries.length > 0,
	);
	return known.sort((a, b) => compareVersions(b.version, a.version))[0] ?? null;
}

/** The build's own next-release page (development builds), or null. */
export const unreleasedNews = (data: NewsData): NewsRelease | null =>
	data.releases.find((r) => r.version === "unreleased" && r.entries.length > 0) ?? null;

export type Platform = "desktop" | "mobile";

/**
 * Where each **Show me** screen exists. `scripts/crew-news-data.ts` (`SHOW`) holds the same table, because a changelog line names
 * the id and the release check refuses an unknown one; `news.test.ts` keeps both equal. A phone never draws a button for a
 * screen it does not have.
 */
export const SHOW_PLATFORMS: Record<string, readonly Platform[]> = {
	"join-server": ["desktop"],
	"server-people": ["desktop", "mobile"],
	"server-settings": ["desktop"],
};

/** Whether the **Show me** button of `show` is drawn on `platform`: the screen is known there. */
export const canShow = (show: string | undefined, platform: Platform): boolean =>
	show !== undefined && (SHOW_PLATFORMS[show]?.includes(platform) ?? false);
