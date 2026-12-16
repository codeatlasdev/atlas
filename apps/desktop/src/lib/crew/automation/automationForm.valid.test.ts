// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { AutomationForm } from "./automationForm.svelte.ts";

// hostd refuses what the form used to accept (`validate` in crates/atlas-host/src/crew/triggers/mod.rs): a file
// automation without a path, a GitHub one with no event or an `issue_assigned` without an assignee, and a chain that
// names a crewmate by anything but its id (it fires only for `from_crewmate == finished id`).
const form = (kind, set = {}) => {
	const f = new AutomationForm();
	f.kind = kind;
	f.prompt = "do it";
	Object.assign(f, set);
	return f;
};

describe("a file automation", () => {
	test("needs a path: a glob alone is refused by hostd, so the form refuses it too", () => {
		const f = form("file", { fileGlob: "**/*.ts" });
		expect(f.valid).toBe(false);
		expect(f.problem).toBe("path");
		f.filePath = "/work/app";
		expect(f.valid).toBe(true);
		expect(f.problem).toBeNull();
	});
});

describe("a GitHub automation", () => {
	test("needs a repository and at least one event (none would never fire)", () => {
		const f = form("github", { githubRepo: "o/r" });
		expect(f.valid).toBe(false);
		expect(f.problem).toBe("events");
		f.toggleGithubEvent("pr_opened", true);
		expect(f.valid).toBe(true);
		expect(form("github", { githubRepo: " " }).problem).toBe("repo");
	});

	test("issue_assigned needs an assignee that is a GitHub login", () => {
		const f = form("github", { githubRepo: "o/r" });
		f.toggleGithubEvent("issue_assigned", true);
		expect(f.valid).toBe(false);
		expect(f.problem).toBe("assignee");
		f.githubAssignee = "bad login";
		expect(f.problem).toBe("assignee");
		f.githubAssignee = "@octo-cat";
		expect(f.valid).toBe(true);
		expect(f.toKind()).toMatchObject({ type: "github", events: ["issue_assigned"], assignee: "octo-cat" });
	});

	test("no assignee is sent when none is typed, and an edited one keeps its login", () => {
		const f = form("github", { githubRepo: "o/r" });
		f.toggleGithubEvent("mention", true);
		expect("assignee" in f.toKind()).toBe(false);
		const g = new AutomationForm();
		g.load({
			id: "t",
			prompt: "p",
			enabled: true,
			kind: { type: "github", repo: "o/r", events: ["issue_assigned"], assignee: "octo", authors: ["owner"] },
		});
		expect(g.valid).toBe(true);
		expect(g.toKind()).toMatchObject({ assignee: "octo", authors: ["owner"] });
	});
});

describe("an after-crewmate automation", () => {
	test("is valid only for a crewmate of the server, stored by id", () => {
		const f = form("crewmate", { crewmateIds: ["c1", "c2"], crewmateChainFrom: "Revisor" });
		expect(f.valid).toBe(false);
		expect(f.problem).toBe("crewmate");
		f.crewmateChainFrom = "c2";
		expect(f.valid).toBe(true);
		expect(f.toKind()).toEqual({ type: "crewmate", from_crewmate: "c2", on: "done" });
	});

	test("one saved by name before is turned into the id of the crewmate of that name", () => {
		const f = new AutomationForm();
		f.load({
			id: "t",
			prompt: "p",
			enabled: true,
			kind: { type: "crewmate", from_crewmate: "revisor", on: "failed" },
		});
		f.useCrewmates([
			{ id: "c1", name: "Ana" },
			{ id: "c2", name: "Revisor" },
		]);
		expect(f.crewmateChainFrom).toBe("c2");
		expect(f.valid).toBe(true);
	});
});

describe("the other kinds keep their rules", () => {
	test("a webhook and a schedule need nothing more", () => {
		expect(form("webhook").valid).toBe(true);
		expect(form("schedule").valid).toBe(true);
		expect(form("service").problem).toBe("service");
	});
});
