/**
 * Load state of one embedded browser tab, driven by the `browser://<tab>` events of the native side
 * (`crates/atlas-desktop/src/browser.rs`). Pure: the component feeds events in, draws `state`.
 *
 * wry reports no failure on any system, so `fail` comes from the webview itself (`browser_fail_*.rs`): WebKit's
 * failed-navigation callbacks, WebKitGTK's `load-failed`, WebView2's `NavigationCompleted`. All use the NSURLError
 * codes as their common vocabulary, or the `HTTP` domain for an error status with nothing to show. `stall` is the
 * frontend's own timer for a load that neither finishes nor fails.
 */
import { m } from "#lib/i18n/m.ts";
import type { Timers } from "#lib/native/loading.ts";

export type LoadEvent =
	| { event: "nav"; url?: string }
	/** The new document replaced what the view showed: from here the page has something of its own to draw. */
	| { event: "commit"; url?: string }
	/** The person pressed Stop on a page that had not answered. */
	| { event: "stop" }
	| { event: "load"; url?: string }
	| { event: "fail"; url?: string; code: number; domain: string; message: string }
	| { event: "stall"; url?: string }
	| { event: "reload" };

export type FailureKind = "refused" | "host" | "tls" | "offline" | "timeout" | "stopped" | "other";

/** What failed, not how it reads: the words are made at display time (`failureHint`), so a language switch reaches a screen that is already showing. */
export interface Failure {
	url: string;
	kind: FailureKind;
	/** The engine's own wording, shown only for `other` (nothing in the catalog can say what it did not name). */
	message: string;
}

export interface LoadState {
	loading: boolean;
	failure: Failure | null;
	/** URL of the navigation in flight: a failure of an older one (superseded) is dropped. */
	url?: string;
	/** The failure is the webview's own report (not the stall timer): a trailing `load` does not clear it. */
	native?: boolean;
}

export const idle: LoadState = { loading: false, failure: null };

const URL_ERROR_DOMAIN = "NSURLErrorDomain";
/** `NSURLErrorCancelled`: the navigation was superseded (a redirect, a newer load); never an error to show. */
const CANCELLED = -999;

/** NSURLError codes (Foundation `NSURLError.h`) by what the user can do about them. */
const KINDS: Record<number, FailureKind> = {
	[-1004]: "refused", // cannotConnectToHost
	[-1003]: "host", // cannotFindHost
	[-1006]: "host", // dnsLookupFailed
	[-1009]: "offline", // notConnectedToInternet
	[-1001]: "timeout", // timedOut
	[-1200]: "tls", // secureConnectionFailed
	[-1201]: "tls", // serverCertificateHasBadDate
	[-1202]: "tls", // serverCertificateUntrusted
	[-1203]: "tls", // serverCertificateHasUnknownRoot
	[-1204]: "tls", // serverCertificateNotYetValid
	[-1205]: "tls", // clientCertificateRejected
	[-1206]: "tls", // clientCertificateRequired
};

const HINTS: Record<Exclude<FailureKind, "other">, () => string> = {
	refused: () => m.workbench_browser_failure_refused(),
	host: () => m.workbench_browser_failure_host(),
	tls: () => m.workbench_browser_failure_tls(),
	offline: () => m.workbench_browser_failure_offline(),
	timeout: () => m.workbench_browser_failure_timeout(),
	stopped: () => m.workbench_browser_stopped(),
};

export function describeFailure(e: { url?: string; code: number; domain: string; message: string }): Failure {
	const kind = e.domain === URL_ERROR_DOMAIN ? (KINDS[e.code] ?? "other") : "other";
	return { url: e.url ?? "", kind, message: e.message };
}

/** One line on what the person can do about it; an unnamed failure shows the engine's words, or says it did not load. */
export function failureHint(f: Failure): string {
	return f.kind === "other" ? f.message || m.workbench_browser_failure_other() : HINTS[f.kind]();
}

export function step(s: LoadState, e: LoadEvent): LoadState {
	switch (e.event) {
		case "nav":
			return { loading: true, failure: null, url: e.url };
		case "reload":
			return { loading: true, failure: null, url: s.failure?.url ?? s.url };
		case "commit":
			return s;
		case "stop":
			return {
				loading: false,
				failure: { url: s.url ?? "", kind: "stopped", message: "" },
				url: s.url,
				native: true,
			};
		case "load":
			// WebKitGTK and WebView2 also "finish" the navigation they just reported as failed.
			return s.native ? s : idle;
		case "stall":
			// Only a load still waiting can stall; a finished or already failed one keeps what it has.
			return s.loading
				? {
						loading: false,
						failure: describeFailure({ url: e.url, code: -1001, domain: URL_ERROR_DOMAIN, message: "" }),
						url: s.url,
					}
				: s;
		case "fail":
			if (e.code === CANCELLED && e.domain === URL_ERROR_DOMAIN) return s;
			if (s.url && e.url && e.url !== s.url) return s;
			return { loading: false, failure: describeFailure(e), url: s.url ?? e.url, native: true };
	}
}

/** A first navigation that has drawn nothing for this long says it is still loading (the stall timer ends it later). */
export const WAIT_AFTER_MS = 3000;

/** Tabs whose view has committed a document: it stays on screen while the next one loads, also across a remount. */
const painted = new Set<string>();

const clock: Timers = { set: (fn, ms) => setTimeout(fn, ms), clear: (id) => clearTimeout(id as number) };

/**
 * When a browser tab with nothing on screen yet says it is waiting. `follow` takes each event after `step`; `onChange`
 * turns the waiting screen on and off.
 */
export function createWaiting(tab: string, onChange: (waiting: boolean) => void, timers: Timers = clock) {
	let timer: unknown;
	let waiting = false;
	const set = (v: boolean) => {
		if (v !== waiting) onChange((waiting = v));
	};
	const disarm = () => timers.clear(timer);
	return {
		follow(s: LoadState, e: LoadEvent) {
			// A failed load also "finishes" on some engines: that is not a page.
			if (e.event === "commit" || (e.event === "load" && !s.failure)) painted.add(tab);
			if (painted.has(tab) || !s.loading) {
				disarm();
				set(false);
			} else if (e.event === "nav" && !waiting) {
				// A navigation that replaces one not yet shown gets its own time.
				disarm();
				timer = timers.set(() => set(true), WAIT_AFTER_MS);
			}
		},
		dispose: disarm,
	};
}
