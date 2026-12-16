// @ts-nocheck
import { describe, test, expect } from "bun:test";
import { projectForServer } from "./projectRef.ts";

// Incident: picking "ac" sent the crew server /Users/luancoleto/Projetos/codeatlasdev/ac; the agent started in a folder
// that does not exist there and every task ended "agent exited (code 1)".
const ac = { name: "ac", path: "/Users/luancoleto/Projetos/codeatlasdev/ac", branch: "feat/portal-cliente" };

describe("projectForServer", () => {
	test("a crew server gets the git origin and branch, never the Mac path", () => {
		const r = projectForServer(
			ac,
			"https://github.com/codeatlasdev/ac.git",
			"ssh:atlas-crew@atlas-test-server",
		);
		expect(r).toEqual({
			ok: true,
			project: {
				kind: "git",
				name: "ac",
				url: "https://github.com/codeatlasdev/ac.git",
				branch: "feat/portal-cliente",
			},
		});
	});

	test("a project with no remote is an error for a crew server, not a Mac path it cannot open", () => {
		const r = projectForServer(ac, null, "ssh:atlas-crew@atlas-test-server");
		expect(r.ok).toBe(false);
		expect(r.error).toContain("no git remote");
	});

	test("this Mac's own hostd keeps the local path", () => {
		const r = projectForServer(ac, "https://github.com/codeatlasdev/ac.git", "");
		expect(r).toEqual({
			ok: true,
			project: { kind: "path", name: "ac", path: ac.path, branch: "feat/portal-cliente" },
		});
	});
});

// Live check of the recruit flow: hostd lists a crewmate's project as `{kind, url}` or `{kind, path}`, never with a
// `name`, so every client that read `project.name` showed no project: the empty thread's starters never named it and the
// sidebar never grouped crewmates by project. The shape below is what the real hostd writes (crewmate_list.json).
describe("projectName", () => {
	test("names a project from what hostd lists: the repo of a git URL, the folder of a path", async () => {
		const { projectName } = await import("./projectRef.ts");
		const { default: list } = await import("../../../../../testdata/crew/crewmate_list.json", {
			with: { type: "json" },
		});
		const listed = list.crewmates.map((c) => c.project).filter(Boolean);
		expect(listed.length).toBeGreaterThan(0);
		expect(listed.every((p) => p.name === undefined)).toBe(true);
		expect(listed.map(projectName)).toEqual(["atlas"]);
		expect(projectName({ kind: "path", path: "/srv/demo-app/" })).toBe("demo-app");
		expect(projectName({ kind: "git", url: "git@github.com:o/my-repo.git" })).toBe("my-repo");
		expect(projectName({ kind: "path", name: "Shown name", path: "/srv/x" })).toBe("Shown name");
		expect(projectName(undefined)).toBeNull();
	});
});
