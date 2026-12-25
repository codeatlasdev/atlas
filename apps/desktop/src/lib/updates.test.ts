// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import {
	CHECK_EVERY_MS,
	CHANNELS,
	DEFAULT_CHANNEL,
	EMPTY_PREFS,
	EMPTY_PROGRESS,
	badgeLabel,
	badgesFor,
	blurbOf,
	cardState,
	channelOfVersion,
	compareVersions,
	confirmCopy,
	laneStates,
	offerLine,
	parseChannelState,
	parseChannelViews,
	prereleaseBadge,
	dateOf,
	formatBytes,
	finishOutcome,
	finishToast,
	managedView,
	isSkipped,
	justUpdated,
	parseNotes,
	inScope,
	scopeGroups,
	takeAreas,
	parsePrefs,
	percent,
	phaseFromLog,
	reduceProgress,
	selectNotes,
	shouldNotify,
	shouldRecheck,
	showPill,
	splitItem,
	stepsFrom,
	stripVersionHeading,
	updateHeadline,
	updateStatus,
	versionAnchor,
	channelCopy,
	channelName,
	channelText,
	kindLabel,
	prereleaseLabel,
	stageNote,
	stageText,
	stepLabel,
} from "./updates.ts";
import { m } from "#lib/i18n/m.ts";
import { inLocale } from "../../test/locale.ts";
import { searchSettings } from "./settings/index.ts";
import fixture from "./__fixtures__/channel-views.json";
import managedFixture from "./__fixtures__/managed-progress.json";

const rel = (version) => ({ version, url: "", published_at: "", notes: "" });
const prefs = (p = {}) => ({ ...EMPTY_PREFS, ...p });

describe("compareVersions", () => {
	test("numeric, not lexical; pre-release before release", () => {
		expect(compareVersions("1.10.0", "1.9.9")).toBe(1);
		expect(compareVersions("1.0.0", "1.0.0")).toBe(0);
		expect(compareVersions("1.0.0-rc.1", "1.0.0")).toBe(-1);
		expect(compareVersions("v1.0.1", "1.0.0")).toBe(1);
	});

	test("pre-release identifiers follow SemVer precedence", () => {
		expect(compareVersions("1.4.0-alpha.10", "1.4.0-alpha.9")).toBe(1);
		expect(compareVersions("1.4.0-alpha.9", "1.4.0-alpha.10")).toBe(-1);
		expect(compareVersions("1.4.0-alpha.3", "1.4.0-beta.1")).toBe(-1);
		expect(compareVersions("1.4.0-beta.2", "1.4.0-rc.1")).toBe(-1);
		expect(compareVersions("1.4.0-rc.1", "1.4.0")).toBe(-1);
		expect(compareVersions("1.4.0-alpha", "1.4.0-alpha.1")).toBe(-1);
		expect(compareVersions("1.4.0-1", "1.4.0-alpha")).toBe(-1);
		expect(compareVersions("1.5.0-alpha.1", "1.4.0")).toBe(1);
	});

	test("build metadata is ignored", () => {
		expect(compareVersions("1.3.0+b2", "1.3.0+b1")).toBe(0);
		expect(compareVersions("1.3.0-beta.1+x", "1.3.0-beta.1")).toBe(0);
	});
});

describe("channelOfVersion", () => {
	test.each([
		["1.3.0", "stable"],
		["v1.3.0", "stable"],
		["1.4.0-rc.1", "beta"],
		["1.4.0-beta.2", "beta"],
		["1.4.0-alpha.3", "alpha"],
		["1.4.0-alpha", "alpha"],
		["1.4.0-nightly.1", null],
		["garbage", null],
		["", null],
	])("%s → %s", (v, want) => expect(channelOfVersion(v)).toBe(want));
});

describe("prereleaseBadge", () => {
	test("alpha / beta / rc for prereleases, nothing for a release or unknown label", () => {
		expect(prereleaseBadge("1.4.0-alpha.3")).toBe("alpha");
		expect(prereleaseBadge("1.4.0-beta.2")).toBe("beta");
		expect(prereleaseBadge("1.4.0-rc.1")).toBe("rc");
		expect(prereleaseBadge("1.4.0")).toBeNull();
		expect(prereleaseBadge("1.4.0-nightly.1")).toBeNull();
		expect(prereleaseBadge("junk")).toBeNull();
	});
	test("the badge text is the channel's name, and RC for a release candidate", () => {
		expect(["alpha", "beta", "rc"].map(prereleaseLabel)).toEqual(["Alpha", "Beta", "RC"]);
	});
});

// The fixture is written by the real Rust serializer (`channel_views_fixture_is_the_real_serialization`).
describe("contract with the Rust serializer", () => {
	test("channel views parse with their snake_case keys", () => {
		const views = parseChannelViews(fixture.views);
		expect(views.map((v) => v.channel)).toEqual(["stable", "beta", "alpha"]);
		const beta = views[1];
		expect(beta.risk_label).toBe(fixture.views[1].risk_label);
		expect(beta.switch_to).toBe(fixture.views[1].switch_to);
		expect(beta.offered).toBe("1.4.0-beta.2");
		expect(beta.tag).toBe("v1.4.0-beta.2");
		expect(beta.action).toBe("update");
		expect(views[0].selected).toBe(true);
		expect(views[0].alpha_era_note).toBe(fixture.views[0].alpha_era_note);
	});

	test("an offline check (no tag, no offer) still parses", () => {
		const views = parseChannelViews(fixture.offline);
		expect(views).toHaveLength(3);
		for (const v of views) {
			expect(v.offered).toBeNull();
			expect(v.tag).toBeNull();
			expect(v.action).toBe("none");
		}
		expect(views.find((v) => v.selected)?.channel).toBe("beta");
	});

	test("a downgrade offer is carried", () => {
		expect(parseChannelViews(fixture.ahead)[0].action).toBe("downgrade");
	});

	test("channel state parses", () => {
		expect(parseChannelState(fixture.state)).toEqual({
			channel: "beta",
			stage: fixture.state.stage,
			stage_note: fixture.state.stage_note,
			env_override: false,
		});
		expect(parseChannelState(fixture.state_override).env_override).toBe(true);
	});

	test("camelCase drift is rejected, not silently accepted", () => {
		const camel = fixture.views.map(({ risk_label, ...r }) => ({ ...r, riskLabel: risk_label }));
		expect(() => parseChannelViews(camel)).toThrow();
		expect(() => parseChannelViews("nope")).toThrow();
		expect(() => parseChannelViews([{ channel: "nightly" }])).toThrow();
		expect(() => parseChannelState({ channel: "beta" })).toThrow();
	});

	test("the Release payload keeps its keys", () => {
		const r = fixture.release;
		expect(r.update).toMatchObject({ channel: "beta", action: "update", downgrade: false, app_behind: true });
		expect(r.downgrade).toMatchObject({
			action: "downgrade",
			downgrade: true,
			app_ahead: true,
			app_behind: false,
		});
		expect(r.none).toMatchObject({ action: "none", cli_behind: false, cli_ahead: false });
		// #313: a withdrawn running version carries its reason (null otherwise), straight from the Rust serializer.
		expect(r.yanked.yanked).toEqual({
			version: "1.4.0-beta.1",
			reason: "Corrupts the workspace file on first launch.",
			replacement: "1.4.0-beta.2",
		});
		for (const k of ["update", "downgrade", "none"] as const) expect(r[k].yanked).toBeNull();
	});
});

describe("offerLine", () => {
	const view = (action, offered) => ({ action, offered });
	test("says what the channel offers", () => {
		expect(offerLine(view("update", "1.4.0-beta.2"))).toBe("Offers 1.4.0-beta.2");
		expect(offerLine(view("none", "1.3.0"))).toBe("Nothing newer than what you run");
		expect(offerLine(view("downgrade", "1.3.0"))).toBe("Offers 1.3.0, older than yours");
		expect(offerLine(view("none", null))).toBe("Offer unknown");
	});
});

describe("DEFAULT_CHANNEL", () => {
	// Incident guard: the pre-load fallback of the channel cards was a hard-coded "stable"; it must follow the Rust default.
	test("is the variant marked #[default] on atlas_core::channel::Channel", async () => {
		const rs = await Bun.file(
			new URL("../../../../crates/atlas-core/src/channel.rs", import.meta.url),
		).text();
		const rustDefault = rs.match(/#\[default\]\s*(\w+)/)?.[1]?.toLowerCase();
		expect(DEFAULT_CHANNEL).toBe(rustDefault);
		expect(CHANNELS).toContain(DEFAULT_CHANNEL);
	});
	test("a profile with no channel file is shown following the default, before and after the real state loads", () => {
		const followed = (c) =>
			cardState(parseChannelViews(fixture.views), "1.4.0", c)
				.filter((x) => x.following)
				.map((x) => x.view.channel);
		expect(followed(DEFAULT_CHANNEL)).toEqual([DEFAULT_CHANNEL]);
		expect(parseChannelState(fixture.state_default).channel).toBe(DEFAULT_CHANNEL);
	});
});

describe("cardState", () => {
	const views = () => parseChannelViews(fixture.views);
	test("marks the followed channel and the one matching the running build", () => {
		const cards = cardState(views(), "1.3.0", "stable");
		expect(cards.map((c) => [c.view.channel, c.following, c.installed])).toEqual([
			["stable", true, true],
			["beta", false, false],
			["alpha", false, false],
		]);
		const onAlpha = cardState(views(), "1.4.0-alpha.3", "alpha");
		expect(onAlpha.map((c) => c.installed)).toEqual([false, false, true]);
		expect(onAlpha[2].following).toBe(true);
	});

	test("a build with an unknown label is installed on no card", () => {
		expect(cardState(views(), "1.4.0-nightly.1", "stable").some((c) => c.installed)).toBe(false);
		expect(cardState(views(), undefined, "stable").some((c) => c.installed)).toBe(false);
	});

	test("risk tone and offer line per card", () => {
		const cards = cardState(views(), "1.3.0", "stable");
		expect(cards.map((c) => c.tone)).toEqual(["success", "warn", "error"]);
		expect(cards[1].offer).toBe("Offers 1.4.0-beta.2");
		expect(cards[0].offer).toBe("Nothing newer than what you run");
	});
});

describe("confirmCopy", () => {
	const [stable, beta] = parseChannelViews(fixture.views);
	test("switching to a channel that offers an update never downgrades", () => {
		const c = confirmCopy(beta);
		expect(c.text).toBe(beta.switch_to);
		expect(c.downgrade).toBeNull();
	});
	test("nothing offered: just the switch text", () => {
		expect(confirmCopy(stable).downgrade).toBeNull();
	});
	test("a lower channel offers an explicit, separate downgrade with a warning", () => {
		const [low] = parseChannelViews(fixture.ahead);
		const c = confirmCopy(low);
		expect(c.text).toBe(low.switch_to);
		expect(c.downgrade).toEqual({
			label: "Install 1.3.0 now (downgrade)",
			version: "1.3.0",
			warning: expect.stringContaining("may not be readable"),
		});
	});
});

describe("laneStates", () => {
	test("the followed lane is lit and everything upstream feeds it", () => {
		expect(laneStates("stable", null)).toEqual({ alpha: "feeds", beta: "feeds", stable: "followed" });
		expect(laneStates("beta", null)).toEqual({ alpha: "feeds", beta: "followed", stable: "idle" });
		expect(laneStates("alpha", null)).toEqual({ alpha: "followed", beta: "idle", stable: "idle" });
	});
	test("an unconfirmed pick takes the focus instead of the followed channel", () => {
		expect(laneStates("alpha", "stable")).toEqual({ alpha: "feeds", beta: "feeds", stable: "pending" });
	});
});

describe("selectNotes", () => {
	const all = [rel("1.0.0"), rel("1.0.2"), rel("0.9.0"), rel("1.0.1"), rel("1.0.2"), rel("1.0.3")];
	test("every version in (installed, latest], newest first, deduplicated", () => {
		expect(selectNotes(all, "1.0.0", "1.0.2").map((r) => r.version)).toEqual(["1.0.2", "1.0.1"]);
	});
	test("installed == latest yields just that release", () => {
		expect(selectNotes(all, "1.0.1", "1.0.1").map((r) => r.version)).toEqual(["1.0.1"]);
	});
	test("nothing newer yields nothing", () => {
		expect(selectNotes(all, "1.0.3", "1.0.3").map((r) => r.version)).toEqual(["1.0.3"]);
		expect(selectNotes([rel("1.0.0")], "1.0.0", "1.0.2")).toEqual([]);
	});
});

describe("skip", () => {
	test("skips exactly that version; a newer one comes back", () => {
		const p = prefs({ skipped: "1.0.2" });
		expect(isSkipped(p, "1.0.2")).toBe(true);
		expect(isSkipped(p, "1.0.3")).toBe(false);
		expect(isSkipped(p, null)).toBe(false);
	});
	test("pill hides when skipped, linked, or nothing is available", () => {
		expect(showPill(true, false, prefs(), "1.0.2")).toBe(true);
		expect(showPill(true, false, prefs({ skipped: "1.0.2" }), "1.0.2")).toBe(false);
		expect(showPill(true, true, prefs(), "1.0.2")).toBe(false);
		expect(showPill(false, false, prefs(), "1.0.2")).toBe(false);
	});
	test("persisted shape survives a round trip and garbage", () => {
		const p = prefs({
			skipped: "1.0.2",
			notified: "1.0.2",
			lastSeen: "1.0.1",
			auto: false,
			pathOffered: true,
		});
		expect(parsePrefs(JSON.parse(JSON.stringify(p)))).toEqual(p);
		expect(parsePrefs(undefined)).toEqual(EMPTY_PREFS);
		expect(parsePrefs({ skipped: 5, auto: "no" })).toEqual({ ...EMPTY_PREFS, auto: true });
	});
});

describe("shouldNotify", () => {
	const on = { notificationsOn: true, linked: false };
	test("once per version", () => {
		expect(shouldNotify(prefs(), "1.0.2", on)).toBe(true);
		expect(shouldNotify(prefs({ notified: "1.0.2" }), "1.0.2", on)).toBe(false);
		expect(shouldNotify(prefs({ notified: "1.0.2" }), "1.0.3", on)).toBe(true);
	});
	test("not when notifications are off, dev build, skipped or no version", () => {
		expect(shouldNotify(prefs(), "1.0.2", { ...on, notificationsOn: false })).toBe(false);
		expect(shouldNotify(prefs(), "1.0.2", { ...on, linked: true })).toBe(false);
		expect(shouldNotify(prefs({ skipped: "1.0.2" }), "1.0.2", on)).toBe(false);
		expect(shouldNotify(prefs(), null, on)).toBe(false);
	});
});

describe("justUpdated", () => {
	test("only when the running version is newer than the last seen one", () => {
		expect(justUpdated(prefs({ lastSeen: "1.0.1" }), "1.0.2")).toBe(true);
		expect(justUpdated(prefs({ lastSeen: "1.0.2" }), "1.0.2")).toBe(false);
		expect(justUpdated(prefs({ lastSeen: "1.0.3" }), "1.0.2")).toBe(false);
		expect(justUpdated(prefs(), "1.0.2")).toBe(false);
	});
});

describe("shouldRecheck", () => {
	test("on focus at most every 6h, and never with auto-check off", () => {
		const now = 10 * CHECK_EVERY_MS;
		expect(shouldRecheck(prefs(), null, now)).toBe(true);
		expect(shouldRecheck(prefs(), now - 1000, now)).toBe(false);
		expect(shouldRecheck(prefs(), now - CHECK_EVERY_MS, now)).toBe(true);
		expect(shouldRecheck(prefs({ auto: false }), null, now)).toBe(false);
	});
});

describe("progress reducer", () => {
	const run = (...events) => events.reduce(reduceProgress, EMPTY_PROGRESS);
	const phase = (id) => ({ kind: "phase", id });
	const states = (s) => s.map((x) => x.state);

	test("phases only move forward", () => {
		expect(run(phase("verify"), phase("download")).at).toBe(1);
		expect(run(phase("nope")).at).toBe(-1);
	});
	test("bytes belong to the current phase and reset on the next", () => {
		const mid = run(phase("download"), { kind: "bytes", done: 50, total: 200 });
		expect(percent(mid)).toBe(25);
		const next = reduceProgress(mid, phase("verify"));
		expect([next.done, next.total, percent(next)]).toEqual([0, 0, null]);
	});
	test("percent clamps and is null while the size is unknown", () => {
		expect(percent({ ...EMPTY_PROGRESS, done: 300, total: 200 })).toBe(100);
		expect(percent({ ...EMPTY_PROGRESS, done: 5, total: 0 })).toBeNull();
	});
	test("the host outcome is remembered", () => {
		const p = run({ kind: "host", state: "needs-restart", live: 2 });
		expect(p.host).toEqual({ state: "needs-restart", live: 2 });
	});
	test("rollback is remembered", () => {
		expect(run({ kind: "rollback", state: "restored" }).rollback).toBe("restored");
		expect(run({ kind: "rollback", state: "failed" }).rollback).toBe("failed");
	});
	test("steps: download is active before any report", () => {
		expect(states(stepsFrom(EMPTY_PROGRESS, "running"))).toEqual([
			"active",
			"pending",
			"pending",
			"pending",
			"pending",
			"pending",
		]);
	});
	test("steps follow the phase; failed marks the active one", () => {
		const p = run(phase("download"), phase("verify"), phase("install-cli"));
		expect(states(stepsFrom(p, "running"))).toEqual([
			"done",
			"done",
			"active",
			"pending",
			"pending",
			"pending",
		]);
		expect(states(stepsFrom(p, "failed"))).toEqual([
			"done",
			"done",
			"failed",
			"pending",
			"pending",
			"pending",
		]);
	});
	test("done completes the install; relaunch waits for the restart", () => {
		expect(states(stepsFrom(EMPTY_PROGRESS, "done"))).toEqual([
			"done",
			"done",
			"done",
			"done",
			"done",
			"pending",
		]);
		expect(states(stepsFrom(EMPTY_PROGRESS, "done", true))[5]).toBe("active");
	});
	test("an older CLI's lines still map to phases", () => {
		expect(phaseFromLog("◆ Downloading v1.0.2...")).toEqual(phase("download"));
		expect(phaseFromLog("◆ Installing...")).toEqual(phase("install-cli"));
		expect(phaseFromLog("◆ Updating Atlas Desktop to v1.0.2...")).toEqual(phase("update-app"));
		expect(phaseFromLog("◆ Downloading Atlas-1.0.2-aarch64.app.tar.gz...")).toEqual(phase("update-app"));
		expect(phaseFromLog("hello")).toBeNull();
	});
	test("a managed install is remembered with who manages it", () => {
		expect(run({ kind: "managed", how: "homebrew" }).managed?.how).toBe("homebrew");
		expect(run({ kind: "managed", how: "package" }).managed?.how).toBe("package");
		expect(EMPTY_PROGRESS.managed).toBeNull();
	});
	test("a managed event does not move the phases", () => {
		const p = run(phase("download"), { kind: "managed", how: "package" });
		expect(p.at).toBe(0);
	});
});

describe("how a finished install ends", () => {
	const run = (...events) => events.reduce(reduceProgress, EMPTY_PROGRESS);

	test("an exit-0 run that installed nothing because another tool owns Atlas is `managed`, never `done`", () => {
		expect(finishOutcome(run({ kind: "managed", how: "homebrew" }))).toBe("managed");
		expect(finishOutcome(run({ kind: "managed", how: "package" }))).toBe("managed");
	});
	test("any other exit-0 run is `done`", () => {
		expect(finishOutcome(EMPTY_PROGRESS)).toBe("done");
		expect(finishOutcome(run({ kind: "phase", id: "install-cli" }))).toBe("done");
	});
	test("the toast never says `up to date` for a managed install", () => {
		const managed = finishToast("update", "managed", { how: "homebrew" });
		expect(managed.text).not.toMatch(/up to date/i);
		expect(managed.text).toMatch(/brew upgrade atlas/);
		expect(managed.level).toBe("info");
		expect(finishToast("update", "managed", { how: "package" }).text).toMatch(/package manager/i);
		expect(finishToast("update", "done", null)).toEqual({ level: "success", text: "Atlas is up to date" });
		expect(finishToast("unlink", "done", null).text).toBe("Back on the release build");
	});
	test("a managed run is not a finished install: no relaunch, steps stay un-ticked", () => {
		const p = run({ kind: "managed", how: "homebrew" });
		expect(states(stepsFrom(p, "managed"))).toEqual([
			"pending",
			"pending",
			"pending",
			"pending",
			"pending",
			"pending",
		]);
	});
	const states = (s) => s.map((x) => x.state);
});

describe("dateOf", () => {
	// Whatever the machine's timezone, a calendar date is that same day (not the UTC day before).
	test("a date-only string is its own local calendar day", () => {
		const expected = new Date(2026, 9, 12).toLocaleDateString("en-US", {
			year: "numeric",
			month: "short",
			day: "numeric",
		});
		expect(dateOf("2026-10-12", "en-US")).toBe(expected);
		expect(dateOf("2026-10-12", "en-US")).toBe("Oct 12, 2026");
	});
	test("impossible or empty dates give nothing", () => {
		expect(dateOf("2026-02-31", "en-US")).toBe("");
		expect(dateOf("", "en-US")).toBe("");
		expect(dateOf("soon", "en-US")).toBe("");
	});
	test("a full timestamp still parses", () => {
		expect(dateOf("2026-10-12T15:00:00Z", "en-US")).toMatch(/Oct 1[23], 2026/);
	});
});

test("formatBytes", () => {
	expect(formatBytes(0)).toBe("");
	expect(formatBytes(512)).toBe("1 KB");
	expect(formatBytes(860 * 1024)).toBe("860 KB");
	expect(formatBytes(12.4 * 1024 * 1024)).toBe("12.4 MB");
});

describe("parseNotes", () => {
	const md = [
		"## [1.2.1] — 2026-10-12",
		"",
		"Faster startup and a new theme system.",
		"",
		"Atlas is in **alpha**: expect bugs. Please [report](https://x.y).",
		"",
		"### Added",
		"",
		"- **Language servers, built in.** Completion for `Rust` and Go.",
		"- **Plain: colon.** Body.",
		"- No title here, just text.",
		"",
		"### Fixed",
		"",
		"- Window drag failed.",
		"  It works again.",
		"- **Faster startup.** First screen loads less:",
		"  - editor",
		"  - charts",
		"",
		"### Weird",
		"",
		"- x",
		"",
		"### Empty",
	].join("\n");
	const n = parseNotes(md);

	test("summary is the first paragraph; the alpha boilerplate is split out", () => {
		expect(n.summary).toBe("Faster startup and a new theme system.");
		expect(n.alpha).toContain("alpha");
	});
	test("groups keep order, map kinds and drop empty ones", () => {
		expect(n.groups.map((g) => [g.kind, g.heading, g.items.length])).toEqual([
			["added", "Added", 3],
			["fixed", "Fixed", 2],
			["other", "Weird", 1],
		]);
	});
	test("`**Title.** body` splits into title and body", () => {
		expect(n.groups[0].items[0]).toEqual({
			title: "Language servers, built in",
			body: "Completion for `Rust` and Go.",
		});
		expect(n.groups[0].items[1].title).toBe("Plain: colon");
	});
	test("a bullet without the convention keeps the whole text as body", () => {
		expect(n.groups[0].items[2]).toEqual({ title: "", body: "No title here, just text." });
	});
	test("continuation lines and nested bullets stay in the body", () => {
		expect(n.groups[1].items[0].body).toBe("Window drag failed.\nIt works again.");
		expect(n.groups[1].items[1].body).toBe("First screen loads less:\n\n- editor\n\n- charts");
	});
	test("notes without summary or groups", () => {
		expect(parseNotes("")).toEqual({ summary: "", alpha: "", groups: [] });
		expect(parseNotes("- **A.** b").groups).toEqual([]);
	});
	test("a bold lead with nothing after it is not a title", () => {
		expect(splitItem("**Only bold**")).toEqual({ title: "", body: "**Only bold**" });
		expect(splitItem("**T** — body")).toEqual({ title: "T", body: "body" });
	});
});

// #1320: the notes sheet takes a scope; an entry says what it is about with `<!-- areas: a, b -->` on its first line.
describe("areas of an entry", () => {
	const md = [
		"## [1.5.0-alpha.31] - 2026-12-17",
		"",
		"### Added",
		"",
		"- **Desktop: a crewmate creator.** Every piece has its own colours. <!-- areas: crew, desktop -->",
		"- **Terminal: faster scrollback.** Nothing about the crew. <!-- areas: terminal -->",
		"- **Crew: a marked entry says what it says.** The prefix is not read when areas exist. <!-- areas: cli -->",
		"- Crew: an old entry with a prefix and no marker.",
		"- **Desktop: the crewmate list sorts by activity.** An old titled entry with the keyword.",
		"- **Windows: a new installer.** Old entry, no crew in it.",
		"  - a nested crew point does not make the entry about the crew",
	].join("\n");
	const items = parseNotes(md).groups[0].items;

	test("the marker is read from the first line and is not text", () => {
		expect(items[0].areas).toEqual(["crew", "desktop"]);
		expect(items[0].body).toBe("Every piece has its own colours.");
		expect(items.map((i) => i.title + i.body).join("")).not.toContain("<!--");
	});
	test("an entry without a marker has no areas", () => {
		expect(items[3].areas).toBeUndefined();
		expect(items[3].body).toBe("Crew: an old entry with a prefix and no marker.");
	});
	test("takeAreas ignores names that are not areas and reports a marker that names none", () => {
		expect(takeAreas("x <!-- areas: crew, nonsense -->")).toEqual({ line: "x", areas: ["crew"] });
		expect(takeAreas("x <!-- areas: nonsense -->").areas).toBeNull();
		expect(takeAreas("x").areas).toBeNull();
	});
	test("the Crew scope keeps what the areas say, whatever the prefix", () => {
		expect(items.map((i) => inScope(i, "crew"))).toEqual([true, false, false, true, true, false]);
	});
	test("scopeGroups drops the entries of other areas and a group left empty", () => {
		const g = scopeGroups(parseNotes(md).groups, "crew");
		expect(g[0].items.map((i) => i.title || i.body)).toEqual([
			"Desktop: a crewmate creator",
			"Crew: an old entry with a prefix and no marker.",
			"Desktop: the crewmate list sorts by activity",
		]);
		expect(scopeGroups(parseNotes("### Fixed\n- **A.** b <!-- areas: cli -->").groups, "crew")).toEqual([]);
	});
});

// The releases before the marker have to show something in the Crew sheet: the real changelog, the real fallback.
// #1224: a Crew headline's `Try:` line and its `<!-- show: id -->` / `<!-- internal -->` markers sit under the entry; the sheet
// shows the Try sentence as part of the entry and never the markers.
describe("a Try line under an entry", () => {
	test("is part of the entry's body, the markers are not text", () => {
		const parsed = parseNotes(
			[
				"### Added",
				"- **Crew: invite.** The owner invites. <!-- areas: crew -->",
				"  Try: Press Invite someone. <!-- show: server-people -->",
				"- **Crew: audit.** internals <!-- areas: crew -->",
				"  <!-- internal -->",
			].join("\n"),
		);
		const [invite, audit] = parsed.groups[0].items;
		expect(invite.body).toBe("The owner invites.\nTry: Press Invite someone.");
		expect(invite.areas).toEqual(["crew"]);
		expect(audit.body).toBe("internals");
	});
});

describe("the Crew scope on the changelog as released", () => {
	const text = readFileSync(`${import.meta.dir}/../../../../CHANGELOG.md`, "utf8");
	const section = (v) => text.split(/^## \[/m).find((s) => s.startsWith(`${v}]`)) ?? "";
	const crew = (v) => scopeGroups(parseNotes(section(v)).groups, "crew").flatMap((g) => g.items);

	test("1.5.0-alpha.30 (a Crew release) lists its Crew entries, not the one about atlas run --heavy", () => {
		const titles = crew("1.5.0-alpha.30").map((i) => i.title || i.body);
		expect(titles.length).toBeGreaterThan(10);
		expect(titles.some((t) => t.startsWith("Crew: Full bypass"))).toBe(true);
		expect(titles.some((t) => t.includes("atlas run --heavy"))).toBe(false);
	});
	test("1.5.0-alpha.31 lists the crewmate creator, which is written 'Desktop: …'", () => {
		expect(crew("1.5.0-alpha.31").map((i) => i.title)).toContain(
			"Desktop: a crewmate creator where every piece has its own colours, and two rubber ducks",
		);
	});
});

test("badgesFor", () => {
	expect(badgesFor("1.2.1", "1.1.0", "1.2.1", false)).toEqual(["latest"]);
	expect(badgesFor("1.1.0", "1.1.0", "1.2.1", false)).toEqual(["installed"]);
	expect(badgesFor("1.2.1", "1.2.1", "1.2.1", false)).toEqual(["latest", "installed"]);
	expect(badgesFor("1.2.1", "1.2.1", "1.2.1", true)).toEqual(["latest", "new"]);
	expect(badgesFor("1.2.0", "1.1.0", "1.2.1", false)).toEqual([]);
});

test("versionAnchor is a safe DOM id", () => {
	expect(versionAnchor("1.2.1")).toBe("v-1-2-1");
	expect(versionAnchor("1.2.1-rc.1")).toBe("v-1-2-1-rc-1");
});

test("stripVersionHeading drops the leading release heading only", () => {
	expect(stripVersionHeading("## [1.0.1] — 2026-10-11\n\n### Changed\n\n- x")).toBe("### Changed\n\n- x");
	expect(stripVersionHeading("### Changed\n- x")).toBe("### Changed\n- x");
});

test("blurbOf prefers the summary, then the first change, and caps its length", () => {
	expect(blurbOf(parseNotes("Faster startup.\n\n### Added\n- **A.** b"))).toBe("Faster startup.");
	expect(blurbOf(parseNotes("### Fixed\n- **No more flash.** The window opens hidden."))).toBe(
		"No more flash",
	);
	expect(blurbOf(parseNotes("### Fixed\n- Plain `code` text."))).toBe("Plain code text.");
	expect(blurbOf(parseNotes("### Fixed\n- " + "x".repeat(200))).length).toBe(90);
	expect(blurbOf(parseNotes(""))).toBe("");
});

// The "Updated to X" card shows this as plain text, so no markdown syntax may reach it (the sheet renders the same
// source as HTML; the card cannot).
test("blurbOf is plain text: bold, code spans and links lose their syntax in the summary and the title", () => {
	expect(
		blurbOf(parseNotes("**The Windows release.** Installs with `Atlas-Setup.exe`, see [docs](https://x.y).")),
	).toBe("The Windows release. Installs with Atlas-Setup.exe, see docs.");
	expect(
		blurbOf(parseNotes("### Changed\n- **Opening a folder without an `atlas.yaml` now shows it.** Body.")),
	).toBe("Opening a folder without an atlas.yaml now shows it");
	expect(blurbOf(parseNotes("### Fixed\n- **a** and `b`_c_ *d*, [e](https://x.y)"))).not.toMatch(/[`*_\[\]]/);
});

describe("settings search", () => {
	test("the update channel is findable and lives in General", () => {
		for (const q of ["update channel", "beta", "alpha", "stable", "prerelease"]) {
			expect(searchSettings(q).some((e) => e.id === "update-channel" && e.section === "general")).toBe(true);
		}
	});
});

// #278: the fixture is written by the real Rust serializer
// (`managed_package_progress_is_the_real_serialization_the_frontend_reads`): the in-app Update of a
// package install ends in the managed state with the package manager's exact command.
describe("managed package state (#278)", () => {
	test("the real event renders the command, its manager and an Install now when allowed", () => {
		const p = reduceProgress(EMPTY_PROGRESS, managedFixture.apt);
		expect(finishOutcome(p)).toBe("managed");
		expect(managedView(p.managed)).toEqual({
			title: "Atlas is managed by apt",
			command: "sudo apt install ./atlas_1.6.0_amd64.deb",
			installable: true,
		});
	});
	test("a manual one has the command but no Install now", () => {
		const v = managedView(reduceProgress(EMPTY_PROGRESS, managedFixture.pacman_manual).managed);
		expect(v.title).toBe("Atlas is managed by pacman");
		expect(v.command).toBe(managedFixture.pacman_manual.command);
		expect(v.installable).toBe(false);
	});
	test("Homebrew keeps its one-line command and can not be installed from the app", () => {
		const v = managedView(reduceProgress(EMPTY_PROGRESS, managedFixture.homebrew).managed);
		expect(v).toEqual({
			title: "Atlas is managed by Homebrew",
			command: "brew upgrade atlas",
			installable: false,
		});
	});
	test("a package with no known manager has no command to copy", () => {
		const v = managedView({ how: "package" });
		expect(v.command).toBeNull();
		expect(v.installable).toBe(false);
	});
	test("the toast for a package install with a command points at the sheet's command", () => {
		const t = finishToast("update", "managed", reduceProgress(EMPTY_PROGRESS, managedFixture.apt).managed);
		expect(t.level).toBe("info");
		expect(t.text).toContain("sudo apt install ./atlas_1.6.0_amd64.deb");
	});
});

describe("updateStatus", () => {
	const base = {
		relaunchNeeded: false,
		linked: false,
		installing: false,
		checking: false,
		failed: false,
		available: false,
		checked: false,
	};
	const status = (o) => updateStatus({ ...base, ...o });

	// Regression: Settings > Updates showed "Atlas is up to date" and "Checking..." at once (first-user pass, shot 25).
	test("while a check runs there is no verdict, whatever the last check found", () => {
		expect(status({ checking: true, checked: true })).toBe("checking");
		expect(status({ checking: true, checked: true, available: true })).toBe("checking");
		expect(status({ checking: true, failed: true })).toBe("checking");
		expect(updateHeadline("checking", "1.0.0")).not.toMatch(/up to date|available/i);
	});

	test("a finished check says available, current or nothing, one at a time", () => {
		expect(status({ checked: true, available: true })).toBe("available");
		expect(status({ checked: true })).toBe("current");
		expect(status({})).toBe("unknown");
	});

	test("a failed check is no verdict, even after an earlier one found something", () => {
		expect(status({ failed: true, checked: true })).toBe("unknown");
		expect(status({ failed: true, checked: true, available: true })).toBe("unknown");
	});

	test("what does not depend on the network wins over a running check", () => {
		expect(status({ relaunchNeeded: true, checking: true })).toBe("restart");
		expect(status({ linked: true, checking: true, checked: true })).toBe("dev");
		expect(status({ installing: true, checking: true, available: true, checked: true })).toBe("installing");
		expect(status({ relaunchNeeded: true, linked: true, installing: true })).toBe("restart");
	});

	test("every status has its own headline", () => {
		const all = ["restart", "dev", "installing", "checking", "available", "current", "unknown"];
		const lines = all.map((s) => updateHeadline(s, "1.2.3"));
		expect(new Set(lines).size).toBe(all.length);
		expect(updateHeadline("available", "1.2.3")).toBe("Atlas 1.2.3 is available");
	});
});

// The channel copy is written once, in English, in `crates/atlas-core/data/channels.json` (the CLI prints it and the
// website reads it). The desktop shows its own catalog message for each field, picked by the stable channel id, so the
// catalog has to say exactly what the producer says. The fixture is the REAL serialization of `ChannelView` and
// `ChannelState` (the Rust test `channel_views_fixture_is_the_real_serialization`).
describe("channel copy contract", () => {
	const FIELDS = ["label", "promise", "risk_label", "cadence", "switch_to", "alpha_era_note"];
	// Strings of a `ChannelView` that are not copy (ids, enums, versions) and `audience`, which no screen shows.
	const NOT_MAPPED = { channel: true, risk: true, tag: true, offered: true, action: true, audience: true };
	const everyView = [...fixture.views, ...fixture.ahead, ...fixture.offline];

	test("every channel the producer sends has a catalog message, in English equal to the producer's, for every text field", () => {
		expect(new Set(everyView.map((v) => v.channel))).toEqual(new Set(CHANNELS));
		for (const v of everyView) {
			for (const f of FIELDS) {
				if (v[f] === null) continue; // only Stable has an alpha-era note
				expect(channelText(v.channel, f), `${v.channel}.${f}`).toBe(v[f]);
			}
		}
	});

	test("a text field the producer adds is noticed, not silently shown in English", () => {
		for (const v of everyView) {
			for (const [k, value] of Object.entries(v)) {
				if (typeof value !== "string" || k in NOT_MAPPED) continue;
				expect(FIELDS, `the producer sent a new text field "${k}": map it in channelText`).toContain(k);
			}
		}
	});

	test("the stage note is mapped by the stage id", () => {
		for (const s of [fixture.state, fixture.state_default, fixture.state_override]) {
			expect(stageText(s.stage), s.stage).toBe(s.stage_note);
			expect(stageNote(s)).toBe(s.stage_note);
		}
	});

	test("a channel, field or stage the catalog does not know shows the producer's own text", () => {
		const [stable, beta] = parseChannelViews(fixture.views);
		const nightly = { ...stable, channel: "nightly", promise: "Built every night.", label: "Nightly" };
		expect(channelText("nightly", "promise")).toBeNull();
		expect(channelCopy(nightly, "promise")).toBe("Built every night.");
		expect(channelCopy(nightly, "label")).toBe("Nightly");
		// A note the producer adds to a channel the catalog has no note for is shown as sent; none stays none.
		expect(channelCopy({ ...beta, alpha_era_note: "A new note." }, "alpha_era_note")).toBe("A new note.");
		expect(channelCopy(beta, "alpha_era_note")).toBeNull();
		expect(stageText("ga")).toBeNull();
		expect(stageNote({ stage: "ga", stage_note: "Stable is out." })).toBe("Stable is out.");
	});

	test("the mapped copy is read when it is drawn, so a language switch changes it and never the producer's text", async () => {
		const [stable] = parseChannelViews(fixture.views);
		const english = channelCopy(stable, "promise");
		const portuguese = await inLocale("pt-BR", () => channelCopy(stable, "promise"));
		expect(portuguese).not.toBe(english);
		expect(portuguese).toBe(await inLocale("pt-BR", () => m.settings_updates_channel_stable_promise()));
		expect(stable.promise).toBe(english);
		expect(channelName("stable")).toBe(stable.label);
	});
});

describe("copy that depends on the language", () => {
	test("every install step has its own label", () => {
		const ids = ["download", "verify", "install-cli", "update-app", "terminal-host", "relaunch"];
		const labels = ids.map(stepLabel);
		expect(labels.every((l) => l.length > 0)).toBe(true);
		expect(new Set(labels).size).toBe(ids.length);
		// The terminal host step is named like the Settings row of the same thing.
		expect(stepLabel("terminal-host")).toBe(m.settings_host_name());
	});

	test("a known kind of change has the catalog's heading, another keeps the changelog's own", () => {
		expect(kindLabel("fixed", "Fixed")).toBe(m.settings_updates_whats_new_kind_fixed());
		// "New" and "Improved" are aliases the parser maps to a kind: the heading shown is the kind's, not the alias.
		const { groups } = parseNotes("### New\n- a\n### Improved\n- b\n### Experiments\n- c");
		expect(groups.map((g) => kindLabel(g.kind, g.heading))).toEqual([
			m.settings_updates_whats_new_kind_added(),
			m.settings_updates_whats_new_kind_changed(),
			"Experiments",
		]);
		expect(badgeLabel("latest")).not.toBe(badgeLabel("new"));
	});

	test("the terminals still running are counted with their own plural, zero included", () => {
		const text = (count) => m.settings_updates_whats_new_host_terminals({ count });
		expect(text(1)).toContain("1 terminal is still running");
		expect(text(2)).toContain("2 terminals are still running");
		expect(text(0)).not.toMatch(/\b0\b/);
	});

	test("sizes and dates are written the way the display language writes them", async () => {
		const size = 12.4 * 1024 * 1024;
		const date = { year: "numeric", month: "short", day: "numeric" };
		const [bytes, day] = await inLocale("pt-BR", () => [formatBytes(size), dateOf("2026-10-12")]);
		const digits = { minimumFractionDigits: 1, maximumFractionDigits: 1 };
		expect(bytes).toBe(`${new Intl.NumberFormat("pt-BR", digits).format(12.4)} MB`);
		expect(day).toBe(new Date(2026, 9, 12).toLocaleDateString("pt-BR", date));
		expect(bytes).not.toBe(formatBytes(size));
	});
});
