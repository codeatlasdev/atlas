// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { serverVersionOf, versionState } from "./serverVersion.ts";

describe("what a crew server's version says next to this app's", () => {
	test("older, equal and newer are told apart by SemVer precedence, not by text", () => {
		expect(versionState("1.5.0-alpha.9", "1.5.0-alpha.28")).toBe("behind");
		expect(versionState("1.5.0-alpha.28", "1.5.0-alpha.28")).toBe("current");
		expect(versionState("1.10.0", "1.9.9")).toBe("ahead");
		expect(versionState("1.5.0-alpha.28", "1.5.0")).toBe("behind");
		expect(versionState("1.5.0+build7", "1.5.0")).toBe("current");
	});

	test("a version that cannot be read on either side is unknown, never current", () => {
		expect(versionState(null, "1.5.0")).toBe("unknown");
		expect(versionState("1.5.0", undefined)).toBe("unknown");
		expect(versionState("dev", "1.5.0")).toBe("unknown");
	});

	test("the version of an info reply is its semver, without a leading v; an old or odd reply has none", () => {
		expect(serverVersionOf({ version: "1.5.0-alpha.28", caps: [] })).toBe("1.5.0-alpha.28");
		expect(serverVersionOf({ version: "v1.5.0" })).toBe("1.5.0");
		for (const bad of [{}, null, { version: 5 }, { version: "latest" }, { version: "" }]) {
			expect(serverVersionOf(bad)).toBeNull();
		}
	});
});
