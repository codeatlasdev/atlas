// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import {
	createWaiting,
	describeFailure,
	failureHint,
	idle,
	step,
	WAIT_AFTER_MS,
	type LoadEvent,
} from "./browserLoad.ts";
import { m } from "#lib/i18n/m.ts";

// Incident (2026-10-26): http://localhost:1 left a blank white rectangle. WKWebView reports a refused connection only
// as didFailProvisionalNavigation (no `load`, no wry page-load event), so the tab must treat `fail` as the signal.
const NS = "NSURLErrorDomain";
const fail = (code: number, domain = NS, url = "http://localhost:1/"): LoadEvent => ({
	event: "fail",
	url,
	code,
	domain,
	message: "x",
});
const run = (...events: LoadEvent[]) => events.reduce(step, idle);

test("nav starts loading, load ends it", () => {
	expect(run({ event: "nav", url: "http://a/" })).toEqual({ loading: true, failure: null, url: "http://a/" });
	expect(run({ event: "nav", url: "http://a/" }, { event: "load", url: "http://a/" })).toEqual(idle);
});

test("a refused connection fails the load with friendly text", () => {
	const s = run({ event: "nav", url: "http://localhost:1/" }, fail(-1004));
	expect(s.loading).toBe(false);
	expect(s.failure).toMatchObject({ url: "http://localhost:1/", kind: "refused" });
	expect(failureHint(s.failure)).toBe(m.workbench_browser_failure_refused());
});

test("every common NSURLError maps to a kind", () => {
	const kind = (code: number, domain = NS) => describeFailure(fail(code, domain)).kind;
	expect(kind(-1004)).toBe("refused"); // cannotConnectToHost
	expect(kind(-1003)).toBe("host"); // cannotFindHost
	expect(kind(-1200)).toBe("tls"); // secureConnectionFailed
	expect(kind(-1202)).toBe("tls"); // serverCertificateUntrusted
	expect(kind(-1205)).toBe("tls"); // clientCertificateRejected
	expect(kind(-1009)).toBe("offline"); // notConnectedToInternet
	expect(kind(-1001)).toBe("timeout"); // timedOut
	expect(kind(-1005)).toBe("other"); // networkConnectionLost
	expect(kind(1, "SomethingElse")).toBe("other");
});

test("a code from another domain is never read as a URL error", () => {
	expect(describeFailure(fail(-1004, "WebKitErrorDomain")).kind).toBe("other");
});

test("the unknown case still names the failure instead of hiding it", () => {
	const d = describeFailure({ ...fail(-1100), message: "The requested URL was not found" });
	expect(d.kind).toBe("other");
	expect(failureHint(d)).toContain("The requested URL was not found");
	expect(failureHint({ ...d, message: "" })).toBe(m.workbench_browser_failure_other());
});

test("a cancelled navigation (-999: superseded, redirected) is not a failure", () => {
	const s = run({ event: "nav", url: "http://a/" }, fail(-999, NS, "http://a/"));
	expect(s.failure).toBeNull();
	// still loading: the navigation that cancelled it is the one in flight
	expect(s.loading).toBe(true);
});

test("a navigation clears the previous failure; the new load ends clean", () => {
	const failed = run({ event: "nav", url: "http://a/" }, fail(-1004, NS, "http://a/"));
	expect(failed.failure).not.toBeNull();
	const s = [
		{ event: "nav", url: "http://b/" },
		{ event: "load", url: "http://b/" },
	].reduce(step, failed);
	expect(s).toEqual(idle);
});

test("reload clears the failure and shows loading before the page answers", () => {
	const failed = run(fail(-1004));
	expect(step(failed, { event: "reload" })).toMatchObject({ loading: true, failure: null });
});

test("a load that never answers fails as a timeout, once", () => {
	const s = run({ event: "nav", url: "http://slow/" }, { event: "stall", url: "http://slow/" });
	expect(s.loading).toBe(false);
	expect(s.failure.kind).toBe("timeout");
});

test("a stall after the page loaded is ignored", () => {
	const s = run(
		{ event: "nav", url: "http://a/" },
		{ event: "load", url: "http://a/" },
		{ event: "stall", url: "http://a/" },
	);
	expect(s).toEqual(idle);
});

test("a stall after a real failure keeps the real failure", () => {
	const s = run({ event: "nav", url: "http://a/" }, fail(-1004, NS, "http://a/"), {
		event: "stall",
		url: "http://a/",
	});
	expect(s.failure.kind).toBe("refused");
});

test("a late fail for a superseded url does not overwrite the current load", () => {
	const s = run(
		{ event: "nav", url: "http://a/" },
		{ event: "nav", url: "http://b/" },
		fail(-1004, NS, "http://a/"),
	);
	expect(s.failure).toBeNull();
	expect(s.loading).toBe(true);
});

test("events carry the real serialized payload shape of the native side", () => {
	// Exactly what `browser.rs` emits (serde_json), not a hand-written mock.
	const payload = JSON.parse(
		'{"event":"fail","url":"http://localhost:1/","code":-1004,"domain":"NSURLErrorDomain","message":"Could not connect to the server."}',
	);
	const s = run({ event: "nav", url: "http://localhost:1/" }, payload);
	expect(s.failure.kind).toBe("refused");
});

// WebKitGTK emits `load-failed` and then still finishes the load (wry says `load`): the error screen must not give way
// to the blank page. A new navigation or a reload clears it, and a slow page that finishes after the stall timer does too.
test("a finish that trails a native failure keeps the error screen", () => {
	const url = "http://localhost:1/";
	const failed = step(step(idle, { event: "nav", url }), {
		event: "fail",
		url,
		code: -1004,
		domain: "NSURLErrorDomain",
		message: "",
	});
	expect(step(failed, { event: "load", url }).failure?.kind).toBe("refused");
	expect(step(failed, { event: "nav", url }).failure).toBeNull();
	expect(step(step(failed, { event: "reload" }), { event: "load", url }).failure).toBeNull();
	const stalled = step(step(idle, { event: "nav", url }), { event: "stall", url });
	expect(step(stalled, { event: "load", url }).failure).toBeNull();
});

// Regression #1525: a server that takes the connection and stays silent left a white page with no words for 15 s.
/** A tab's load model and waiting state on a clock the test moves. */
function silent(tab: string) {
	let now = 0;
	const due = new Map<number, { at: number; fn: () => void }>();
	let ids = 0;
	const timers = {
		set: (fn: () => void, ms: number) => (due.set(++ids, { at: now + ms, fn }), ids),
		clear: (id: unknown) => void due.delete(id as number),
	};
	let load = idle;
	let waiting = false;
	const w = createWaiting(tab, (v) => (waiting = v), timers);
	return {
		send: (e: LoadEvent) => {
			load = step(load, e);
			w.follow(load, e);
		},
		to(ms: number) {
			now = ms;
			for (const [id, t] of due) if (t.at <= now) (due.delete(id), t.fn());
		},
		dispose: () => w.dispose(),
		get waiting() {
			return waiting;
		},
		get load() {
			return load;
		},
	};
}
const A = "http://127.0.0.1:1/";
const B = "http://127.0.0.1:2/";

test("a silent server: nothing at 2 s, still loading at 5 s, the timeout error at 18 s", () => {
	const t = silent("silent");
	t.send({ event: "nav", url: A });
	t.to(2000);
	expect([t.waiting, t.load.failure]).toEqual([false, null]);
	t.to(5000);
	expect([t.waiting, t.load.failure]).toEqual([true, null]);
	t.to(15_000);
	t.send({ event: "stall", url: A });
	t.to(18_000);
	expect([t.waiting, t.load.failure?.kind]).toEqual([false, "timeout"]);
});

test("a server that answers at 6 s was only slow: the words go at the commit, before the page finished", () => {
	const t = silent("slow");
	t.send({ event: "nav", url: A });
	t.to(5000);
	expect(t.waiting).toBe(true);
	t.to(6000);
	t.send({ event: "commit", url: A });
	expect([t.waiting, t.load.loading, t.load.failure]).toEqual([false, true, null]);
});

test("a page that commits in time never shows it, and neither does a reload or a link from that page", () => {
	const t = silent("fast");
	t.send({ event: "nav", url: A });
	t.to(WAIT_AFTER_MS - 1);
	t.send({ event: "commit", url: A });
	t.to(10_000);
	expect(t.waiting).toBe(false);
	// The old page stays on screen while the new one loads: nothing may replace it.
	t.send({ event: "reload" });
	t.send({ event: "nav", url: A });
	t.to(20_000);
	t.send({ event: "nav", url: B });
	t.to(30_000);
	expect(t.waiting).toBe(false);
	// The same tab moved to another group mounts a new component: its page is still there.
	const moved = silent("fast");
	moved.send({ event: "nav", url: B });
	moved.to(10_000);
	expect(moved.waiting).toBe(false);
});

test("a navigation replaced by another starts its own 3 s; once shown it does not blink", () => {
	const t = silent("replaced");
	t.send({ event: "nav", url: A });
	t.to(2000);
	t.send({ event: "nav", url: B });
	// The engine reports the one it dropped as cancelled.
	t.send(fail(-999, NS, A));
	t.to(4000);
	expect(t.waiting).toBe(false);
	t.to(5000);
	expect([t.waiting, t.load.url]).toEqual([true, B]);
	t.send({ event: "nav", url: A });
	expect(t.waiting).toBe(true);
});

test("Stop ends the wait with a screen that says so, which a trailing finish does not clear", () => {
	const t = silent("stopped");
	t.send({ event: "nav", url: A });
	t.to(4000);
	t.send({ event: "stop" });
	t.send({ event: "load", url: A });
	expect([t.waiting, t.load.loading, t.load.failure?.kind, t.load.failure?.url]).toEqual([
		false,
		false,
		"stopped",
		A,
	]);
	expect(failureHint(t.load.failure)).toBe(m.workbench_browser_stopped());
});

test("a closed tab's timer says nothing", () => {
	const t = silent("closed");
	t.send({ event: "nav", url: A });
	t.dispose();
	t.to(10_000);
	expect(t.waiting).toBe(false);
});
