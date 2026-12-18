// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import {
	describeJoinError,
	holds,
	hostOfKey,
	inputKind,
	parseJoinError,
	serverKey,
	transportOf,
} from "./join.ts";

describe("the key of a server and what it is reached by", () => {
	test("an ssh entry keeps the key it always had and an iroh entry is keyed by its node id", () => {
		expect(serverKey({ host: "atlas-crew@box" })).toBe("ssh:atlas-crew@box");
		expect(serverKey({ host: "atlas-crew@box", transport: "ssh" })).toBe("ssh:atlas-crew@box");
		expect(serverKey({ host: "ab12", transport: "iroh" })).toBe("iroh:ab12");
		expect(hostOfKey("ssh:atlas-crew@box")).toBe("atlas-crew@box");
		expect(hostOfKey("iroh:ab12")).toBe("ab12");
		expect(transportOf("iroh:ab12")).toBe("iroh");
		expect(transportOf("ssh:atlas-crew@box")).toBe("ssh");
	});
});

describe("what a device may do", () => {
	test("a server whose record is not read (ssh, or not yet) is not limited here; a record decides by its scopes", () => {
		expect(holds(undefined, "act")).toBe(true);
		expect(holds({ scopes: ["read"] }, "read")).toBe(true);
		expect(holds({ scopes: ["read"] }, "act")).toBe(false);
		expect(holds({ scopes: [] }, "read")).toBe(false);
	});
});

describe("what was pasted", () => {
	test.each([
		["", "empty"],
		["   \n", "empty"],
		["atlas-mobile://pair?node=ab&code=012345", "link"],
		["  atlas-mobile://pair?node=ab&code=012345\n", "link"],
		["012345", "code"],
		["012 345", "code"],
		["12345", "other"],
		["hello", "other"],
	])("%j is %s", (text, kind) => {
		expect(inputKind(text)).toBe(kind);
	});
});

describe("a failed join says what to do", () => {
	// The kinds are the Rust `DialKind`s, as `DialError` serializes them.
	const kinds = ["bad_link", "bad_code", "code_expired", "unreachable", "not_crew", "other"];

	test("each kind has its own words, and only a network or unexpected failure offers Retry", () => {
		const titles = kinds.map((kind) => describeJoinError({ kind, detail: "d" }).title);
		expect(new Set(titles).size).toBe(kinds.length);
		for (const kind of kinds) {
			const f = describeJoinError({ kind, detail: "d" });
			expect(f.body).not.toBe("");
			expect(f.detail).toBe("d");
			expect(f.retry).toBe(kind === "unreachable" || kind === "other");
		}
	});

	test("a refused pairing is worded by what was typed: a link is asked anew, six digits are rechecked", () => {
		for (const kind of ["bad_code", "code_expired"]) {
			const link = describeJoinError({ kind, detail: "d" }, "link");
			expect(link.title).toBe("That link is wrong or has run out");
			expect(link.body).toContain("new link");
			expect(link.body).not.toContain("six digits");
			expect(link.retry).toBe(false);
		}
		const code = describeJoinError({ kind: "bad_code", detail: "d" }, "code");
		expect(code.title).toBe("That code is wrong");
		expect(code.body).toContain("six digits");
		// What was typed changes nothing about a server that cannot be reached.
		expect(describeJoinError({ kind: "unreachable", detail: "d" }, "link").title).toBe(
			"Can't reach the server",
		);
	});

	test("a rejection is read from the Rust object, a string or an Error", () => {
		expect(parseJoinError({ kind: "bad_code", detail: "bad code" })).toEqual({
			kind: "bad_code",
			detail: "bad code",
		});
		expect(parseJoinError("boom")).toEqual({ kind: "other", detail: "boom" });
		expect(parseJoinError(new Error("boom"))).toEqual({ kind: "other", detail: "boom" });
	});
});
