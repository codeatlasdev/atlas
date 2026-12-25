// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../testdata/crew/crew_browsers_status.json" with { type: "json" };
import { parseSSHTarget } from "./sshTarget.ts";
import { addressText, adminOf, canInstall, errorView, parseProblem, sameAdmin, viewOf } from "./browsers.ts";

// `crew_browsers_status.json` is what the Rust command serializes for the REAL output of `atlas crew browsers status`
// (a host whose capture runtime has nothing installed; one that is ready), so a rename on either side fails here.

describe("viewOf the real status", () => {
	test("a host with nothing installed lists every missing piece, Node first", () => {
		const v = viewOf(fixture.missing);
		expect(v.phase).toBe("missing");
		expect(v.problems.map((p) => p.kind)).toEqual(["runtime", "runner", "runner", "detectors", "browser"]);
	});

	test("the CLI's own 'run atlas crew browsers install' tail is dropped: the Install button is that instruction", () => {
		const v = viewOf(fixture.missing);
		expect(v.problems.map((p) => p.text)).toEqual([
			"runtime: Node.js v24.24.0 is not installed in the capture runtime",
			"runner: runner.mjs is missing",
			"runner: browser.mjs is missing",
			"detectors: missing (the runner imports it)",
			"browser: not installed",
		]);
	});

	test("a ready host is ready, and has nothing to install", () => {
		const v = viewOf(fixture.ready);
		expect(v).toEqual({ phase: "ready" });
		expect(canInstall(v)).toBe(false);
	});
});

describe("canInstall", () => {
	// Node.js is Atlas's own on the server (downloaded by the install), so a missing or wrong one is fixed by Install like
	// every other piece: nothing the person has to do on the server first.
	test("Install is offered for every missing piece, Node.js included", () => {
		expect(canInstall(viewOf(fixture.missing))).toBe(true);
		expect(
			canInstall(viewOf({ ready: false, problems: ["runner: missing, run atlas crew browsers install"] })),
		).toBe(true);
	});

	test("no Install while checking or after an error", () => {
		expect(canInstall({ phase: "checking" })).toBe(false);
		expect(canInstall(errorView("cannot reach ubuntu@srv"))).toBe(false);
	});
});

describe("parseProblem", () => {
	test("kinds follow the CLI's prefixes; anything else is `other`", () => {
		expect(parseProblem("runtime: Node.js v24.24.0 is not installed").kind).toBe("runtime");
		expect(
			parseProblem("browser: 150.0.1 installed, atlas wants 159.0.2: run atlas crew browsers install"),
		).toEqual({ kind: "browser", text: "browser: 150.0.1 installed, atlas wants 159.0.2" });
		expect(parseProblem("libraries: missing libnss3.so, run atlas crew browsers install")).toEqual({
			kind: "libraries",
			text: "libraries: missing libnss3.so",
		});
		expect(parseProblem("something new").kind).toBe("other");
	});
});

describe("the admin address", () => {
	test("is the text field's content: user@host, with :port only when it is not 22", () => {
		expect(addressText(undefined)).toBe("");
		expect(addressText({ target: "ubuntu@srv" })).toBe("ubuntu@srv");
		expect(addressText({ target: "ubuntu@srv", port: 22 })).toBe("ubuntu@srv");
		expect(addressText({ target: "ubuntu@srv", port: 2222 })).toBe("ubuntu@srv:2222");
	});

	test("what is typed round-trips through the registry's shape, IPv6 included", () => {
		for (const typed of ["ubuntu@srv", "ubuntu@srv:2222", "root@[::1]:2200", "root@[fe80::1]"]) {
			const p = parseSSHTarget(typed);
			expect(p.ok).toBe(true);
			expect(addressText(adminOf(p))).toBe(typed);
		}
		expect(adminOf(parseSSHTarget("ubuntu@srv:22"))).toEqual({ target: "ubuntu@srv" });
	});

	test("an absent port is 22 when comparing, so an unchanged field is not saved again", () => {
		expect(sameAdmin({ target: "u@h" }, { target: "u@h", port: 22 })).toBe(true);
		expect(sameAdmin({ target: "u@h", port: 2222 }, { target: "u@h" })).toBe(false);
		expect(sameAdmin(undefined, { target: "u@h" })).toBe(false);
	});
});
