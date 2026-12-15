// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { inherits, livePhones, newcomer } from "./devices.ts";

const phone = (node_id, over = {}) => ({
	node_id,
	name: node_id,
	paired_at: 100,
	scopes: ["read"],
	revoked: false,
	connected: false,
	...over,
});

describe("the phones of a crew server", () => {
	test("revoked phones are not listed, the connected one is first, then the one seen last", () => {
		const list = livePhones([
			phone("old", { last_seen: 10 }),
			phone("gone", { revoked: true, connected: true }),
			phone("now", { connected: true }),
			phone("recent", { last_seen: 50 }),
		]);
		expect(list.map((d) => d.node_id)).toEqual(["now", "recent", "old"]);
	});

	test("the phone that used the code is the one not listed before; a revoked one never counts", () => {
		const before = new Set(["a", "b"]);
		expect(newcomer(before, [phone("a"), phone("b"), phone("c")])?.node_id).toBe("c");
		expect(newcomer(before, [phone("a"), phone("b"), phone("z", { revoked: true })])).toBeUndefined();
	});

	test("a replacement takes the name unless it was the generic one, and always the permissions", () => {
		expect(inherits({ name: " Ana's iPhone ", scopes: ["read", "act"] })).toEqual({
			name: "Ana's iPhone",
			scopes: ["read", "act"],
		});
		expect(inherits({ name: "Atlas Mobile", scopes: ["read"] }).name).toBeNull();
		const scopes = ["read"];
		expect(inherits({ name: "x", scopes }).scopes).not.toBe(scopes);
	});
});
