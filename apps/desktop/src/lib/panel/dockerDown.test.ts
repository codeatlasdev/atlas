// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { splitDocker } from "./serviceState.ts";

const row = (name: string, note_code: string | null, dep?: string, state = "failed") => ({
	name,
	state,
	note_code,
	note_args: dep ? { dep } : {},
});

// Regression (#1572): with Docker off every blocked card asked to be restarted on its own.
describe("splitDocker", () => {
	test("what waits on a service without Docker, however far down, is left to the one retry", () => {
		const { docker, others } = splitDocker([
			row("web", "sched.dependency_failed", "api"),
			row("api", "sched.dependency_failed", "db"),
			row("db", "docker.daemon_down"),
			row("cache", "docker.not_found"),
			row("tool", "sched.exited_error"),
		]);
		expect(docker.map((s) => s.name)).toEqual(["db", "cache"]);
		expect(others.map((s) => s.name)).toEqual(["tool"]);
	});

	test("with Docker fine, a failed dependency stays a problem of its own", () => {
		const problems = [row("api", "sched.dependency_failed", "db"), row("db", "infra.port_closed")];
		expect(splitDocker(problems)).toEqual({ docker: [], others: problems });
	});
});
