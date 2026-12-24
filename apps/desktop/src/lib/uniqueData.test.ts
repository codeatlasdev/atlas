// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** The audit's unchecked lists: release notes, toolchain pins, digest, capabilities, ports. Each is unique on arrival. */
import { expect, test } from "bun:test";
import { parseNotes } from "./updates.ts";
import { parseToolchainStatus } from "./crew/toolchain/wire.ts";
import { parseCapabilities } from "./crew/capabilities.ts";
import { partials } from "./crew/settings/digest.ts";
import { portRows } from "./shell/rightPanel.ts";

// A merged CHANGELOG can carry "### Fixed" twice: What's new keys groups by heading.
test("release notes: a heading written twice is one group with every line", () => {
	const d = parseNotes("### Fixed\n- a\n\n### Added\n- b\n\n### Fixed\n- c\n");
	expect(d.groups.map((g) => [g.heading, g.items.length])).toEqual([
		["Fixed", 2],
		["Added", 1],
	]);
});

test("toolchain: two projects with one pin are one row, unmet if either is", () => {
	const pin = { channel: "1.90", components: ["clippy"], targets: [] };
	const s = parseToolchainStatus({
		projects: [
			{ ...pin, met: true },
			{ ...pin, met: false },
		],
	});
	expect(s.projects.map((p) => p.met)).toEqual([false]);
});

test("digest: one note per source, from the latest start", () => {
	const b = (from) => ({ source: "usage", partial: true, covered_from: from });
	expect(partials({ basis: { a: b(1), b: b(5) } })).toEqual([{ source: "usage", from: 5 }]);
});

test("capabilities: repeated warnings, tools and servers", () => {
	const tool = { name: "t", group: "g" };
	const server = { name: "s", warnings: ["w", "w"] };
	const d = parseCapabilities({
		servers: [server, server],
		effective: { tools: [tool, tool], servers: [{ name: "s", tools: [tool, tool] }, { name: "s" }] },
	});
	expect(d.servers.map((s) => s.warnings)).toEqual([["w"]]);
	expect(d.effective.tools).toHaveLength(1);
	expect(d.effective.servers.map((s) => s.tools.length)).toEqual([1]);
});

test("ports: one port listened on by two processes is one row naming both", () => {
	const rows = portRows(
		[
			{ port: 3000, pid: 1, command: "node" },
			{ port: 3000, pid: 2, command: "bun" },
		],
		[],
		[],
	);
	expect(rows.map((r) => [r.port, r.process])).toEqual([[3000, "node (1), bun (2)"]]);
});
