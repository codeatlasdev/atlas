// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../../testdata/crew/crew_toolchain.json" with { type: "json" };
import { missingParts, parseToolchainStatus } from "./wire.ts";

// The fixture is what hostd's serializer wrote for `crew_toolchain_status` (`UPDATE_FIXTURES=1 cargo test -p atlas-host
// crew::tests::toolchain`), never a hand-written copy: a rename on either side fails here.

describe("crew_toolchain_status", () => {
	test("a server with nothing installed says the whole channel is missing, once per distinct pin", () => {
		const s = parseToolchainStatus(fixture.none);
		expect(s.isolated).toBe(true);
		expect(s.toolchains).toEqual([]);
		expect(s.projects).toHaveLength(1);
		const p = s.projects[0];
		expect(p).toMatchObject({ channel: "1.100.0", file: "rust-toolchain.toml", met: false });
		expect(p.components).toEqual(["rustfmt", "clippy"]);
		expect(p.targets).toEqual(["aarch64-apple-darwin"]);
		expect(p.missing.toolchain).toBe(true);
	});

	test("a channel without its component and target names exactly those, in the order hostd lists them", () => {
		const s = parseToolchainStatus(fixture.partial);
		expect(s.toolchains).toEqual(["1.100.0-x86_64-unknown-linux-gnu"]);
		const p = s.projects[0];
		expect(p.missing).toEqual({
			toolchain: false,
			components: ["clippy"],
			targets: ["aarch64-apple-darwin"],
		});
		expect(missingParts(p)).toBe("clippy, aarch64-apple-darwin");
	});

	test("a met pin is met and lacks nothing", () => {
		const p = parseToolchainStatus(fixture.met).projects[0];
		expect(p.met).toBe(true);
		expect(missingParts(p)).toBe("");
	});

	test("a server whose crewmates are not their own users has no shared home", () => {
		expect(parseToolchainStatus(fixture.not_isolated)).toEqual({
			isolated: false,
			toolchains: [],
			projects: [],
		});
	});

	test("anything that is not a reply reads as unknown, and a pin without a channel is dropped", () => {
		expect(parseToolchainStatus(null)).toBeNull();
		expect(parseToolchainStatus("nope")).toBeNull();
		expect(parseToolchainStatus([])).toBeNull();
		const s = parseToolchainStatus({
			isolated: true,
			projects: [{ file: "x" }, { channel: "stable" }],
			extra: 1,
		});
		expect(s.projects.map((p) => p.channel)).toEqual(["stable"]);
		expect(s.projects[0].met).toBe(false);
	});
});
