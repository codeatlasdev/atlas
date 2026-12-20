// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { SHOW, buildNews } from "../../../../../scripts/crew-news-data.ts";
import { SHOW_PLATFORMS, canShow, latestNews, lineIn, newsSince, unreleasedNews } from "./news.ts";

// The producer's own output (scripts/crew-news.ts, from a CHANGELOG and the catalog), not a hand-made shape.
const CHANGELOG = [
	"## [Unreleased]",
	"### Added",
	"- **Crew: next thing.** b <!-- areas: crew -->",
	"  Try: Do the next thing.",
	"## [1.5.0-alpha.32] - 2026-12-21",
	"### Added",
	"- **Crew: invite a person with a link.** b <!-- areas: crew, desktop -->",
	"  Try: Open the settings of a crew server, choose People and press Invite someone. <!-- show: server-people -->",
	"- **Crew: join with a code.** b <!-- areas: crew -->",
	"  Try: Press Add a crew server and choose Join with a code or link. <!-- show: join-server -->",
	"## [1.5.0-alpha.31] - 2026-12-17",
	"### Added",
	"- **Desktop: a new terminal font.** b <!-- areas: desktop -->",
	"## [1.5.0-alpha.30] - 2026-12-16",
	"### Added",
	"- **Crew: older thing.** b <!-- areas: crew -->",
	"  Try: Do the older thing.",
	"## [1.4.9] - 2026-11-01",
	"### Added",
	"- **Crew: ancient thing.** b <!-- areas: crew -->",
	"  Try: Do the ancient thing.",
].join("\n");
const catalog = {
	en: {},
	"pt-BR": {
		crew_news_invite_a_person_with_a_link_title: "Convide uma pessoa com um link",
		crew_news_invite_a_person_with_a_link_try: "Abra as configurações de um crew server e escolha Pessoas.",
	},
};
const data = JSON.parse(JSON.stringify(buildNews(CHANGELOG, catalog, { unreleased: true })));

test("a skipped version (two updates at once) lists both versions' headlines, newest first", () => {
	const since = newsSince(data, "1.4.9", "1.5.0-alpha.32");
	expect(since.map((r) => r.version)).toEqual(["1.5.0-alpha.32", "1.5.0-alpha.30"]);
	expect(since[0].entries.map((e) => e.id)).toEqual(["invite_a_person_with_a_link", "join_with_a_code"]);
});

test("a version with no headline to try (alpha.31) is left out, and the range is (seen, running]", () => {
	expect(newsSince(data, "1.5.0-alpha.30", "1.5.0-alpha.32").map((r) => r.version)).toEqual([
		"1.5.0-alpha.32",
	]);
	// A later version than the app runs, and the build's own next release, are not news of this version.
	expect(newsSince(data, "1.4.9", "1.5.0-alpha.30").map((r) => r.version)).toEqual(["1.5.0-alpha.30"]);
});

test("a first run, or an app that is up to date, has nothing new", () => {
	expect(newsSince(data, null, "1.5.0-alpha.32")).toEqual([]);
	expect(newsSince(data, "1.5.0-alpha.32", "1.5.0-alpha.32")).toEqual([]);
});

test("up to date shows the newest release that has something to try, at or before the running version", () => {
	expect(latestNews(data, "1.5.0-alpha.32").version).toBe("1.5.0-alpha.32");
	// The app runs alpha.31, which has nothing for the Crew: the last release that had something is alpha.30.
	expect(latestNews(data, "1.5.0-alpha.31").version).toBe("1.5.0-alpha.30");
	expect(latestNews(data, "1.0.0")).toBeNull();
});

test("a development build's next release is its own block, never a version in the range", () => {
	expect(unreleasedNews(data).entries.map((e) => e.id)).toEqual(["next_thing"]);
	expect(unreleasedNews({ releases: data.releases.filter((r) => r.version !== "unreleased") })).toBeNull();
});

test("every line reads in the display language, with English for what is not translated", () => {
	const invite = data.releases[1].entries[0];
	expect(lineIn(invite.title, "pt-BR")).toBe("Convide uma pessoa com um link");
	expect(lineIn(invite.title, "en")).toBe("Invite a person with a link");
	expect(lineIn(invite.title, "de")).toBe("Invite a person with a link");
	const join = data.releases[1].entries[1];
	expect(lineIn(join.try, "pt-BR")).toBe(join.try.en);
});

test("Show me: the screens the app knows, hidden where the platform lacks them; the table is the changelog's", () => {
	expect(canShow("join-server", "desktop")).toBe(true);
	expect(canShow("join-server", "mobile")).toBe(false);
	expect(canShow("server-people", "mobile")).toBe(true);
	expect(canShow("nowhere", "desktop")).toBe(false);
	expect(canShow(undefined, "desktop")).toBe(false);
	expect(SHOW_PLATFORMS).toEqual(SHOW);
});
