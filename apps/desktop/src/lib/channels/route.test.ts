// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { recipients } from "./route.ts";

// The cases of `channels_tests.rs` and `mentioned` of `channels.rs`.
const member = (item, handle) => ({ item, handle, name: handle, agent: "omp", state: "idle" });
const claude = member("chat:a", "Claude-Code");
const omp = member("chat:b", "omp");
const to = (text, last = []) => recipients(text, [claude, omp], last).map((m) => m.handle);

test("with names only those, else the ones addressed last, else all", () => {
	expect(to("hello")).toEqual(["Claude-Code", "omp"]);
	expect(to("@omp only you.")).toEqual(["omp"]);
	expect(to("and now?", ["chat:b"])).toEqual(["omp"]);
	expect(to("@claude-code and @omp", ["chat:b"])).toEqual(["Claude-Code", "omp"]);
	expect(to("@all", ["chat:b"])).toEqual(["Claude-Code", "omp"]);
	expect(to("mail me@example.com", ["chat:a"])).toEqual(["Claude-Code"]);
});
