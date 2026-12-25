import { describe, expect, test } from "bun:test";
import { foreignRemotes } from "./remotes.ts";

describe("foreignRemotes", () => {
	test("names every crew server and remote host the instance knows that is not a fixture", () => {
		const found = foreignRemotes(
			{
				servers: [{ host: "atlas-crew@router" }, { host: "node123", transport: "iroh" }, { host: "fixture@box" }],
				projects: [{ host: "devbox" }, { host: null }, {}],
				sshHosts: ["devbox", "nas"],
			},
			"fixture@box, other",
		);
		expect(found).toEqual(["atlas-crew@router", "node123", "devbox", "nas"]);
	});

	test("an instance with only this computer has none", () => {
		expect(foreignRemotes({ servers: [], projects: [{ host: null }] }, undefined)).toEqual([]);
	});
});
