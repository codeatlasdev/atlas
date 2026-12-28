// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The project chat client over a real hostd with a scripted engine (`chat/testdata/replay.mjs` speaking claude's
// recorded frames). Needs the `atlas` binary (`ATLAS_TEST_BIN`, else `target/debug/atlas`); skipped without it.
import type { Subprocess } from "bun";
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { viewTurn } from "#lib/chat/view.ts";
import { Conversation } from "./conversation.ts";
import type { Call } from "./outbox.ts";
import type { Words } from "./thread.ts";

const root = join(import.meta.dir, "../../../../..");
const bin = process.env.ATLAS_TEST_BIN || join(root, "target/debug/atlas");
const testdata = join(root, "crates/atlas-host/src/chat/testdata");

const words: Words = {
	error: (e) => String((e as { code?: string }).code ?? e),
	offline: (e) => (e as { code?: string }).code === "offline",
	turnFailed: () => "failed",
	trustFirst: () => "trust",
};

const memory = () => {
	const held = new Map<string, string>();
	return {
		getItem: (k: string) => held.get(k) ?? null,
		setItem: (k: string, v: string) => void held.set(k, v),
	};
};

// A real hostd and engine process answer in their own time: there is no clock to drive here.
async function until(what: string, ok: () => boolean) {
	for (let i = 0; i < 400; i++) {
		if (ok()) return;
		await Bun.sleep(25);
	}
	throw new Error(`timed out: ${what}`);
}

describe.skipIf(!existsSync(bin))("project chat over hostd", () => {
	let dir: string;
	let hostd: Subprocess;
	let socket: { write: (s: string) => number; end: () => void };
	let id = 0;
	const waiting = new Map<number, PromiseWithResolvers<unknown>>();
	const pushed: ((raw: unknown) => void)[] = [];
	let down = false;

	const call: Call = <T>(cmd: string, args: Record<string, unknown>) => {
		if (down) return Promise.reject(Object.assign(new Error("offline"), { code: "offline" }));
		const reply = Promise.withResolvers<unknown>();
		waiting.set(++id, reply);
		socket.write(`${JSON.stringify({ id, cmd, args })}\n`);
		return reply.promise as Promise<T>;
	};

	beforeAll(async () => {
		dir = mkdtempSync(join(tmpdir(), "atlas-chat-"));
		for (const f of ["home", "work", "bin", "hostd"]) mkdirSync(join(dir, f));
		const fake = join(dir, "bin/claude");
		writeFileSync(
			fake,
			// A folder says which recorded turn its engine plays.
			`#!/bin/sh\nexec '${process.execPath}' '${join(testdata, "replay.mjs")}' "${testdata}/claude-$(cat ./recording 2>/dev/null || echo approval).jsonl" '${dir}' "$@"\n`,
		);
		chmodSync(fake, 0o755);
		const env: Record<string, string> = {
			HOME: join(dir, "home"),
			PATH: `${join(dir, "bin")}:/usr/bin:/bin`,
			SHELL: "/bin/sh",
		};
		hostd = Bun.spawn([bin, "hostd", "--dir", join(dir, "hostd")], { env, stdout: "ignore", stderr: "pipe" });
		const sock = join(dir, "hostd/hostd.sock");
		await until("socket", () => existsSync(sock) && existsSync(join(dir, "hostd/hostd.token")));
		let buffered = "";
		const hello = Promise.withResolvers<void>();
		let greeted = false;
		socket = await Bun.connect({
			unix: sock,
			socket: {
				data: (_, bytes) => {
					buffered += bytes.toString();
					const lines = buffered.split("\n");
					buffered = lines.pop()!;
					for (const line of lines) {
						const v = JSON.parse(line);
						if (!greeted) {
							greeted = true;
							hello.resolve();
						} else if (v.ev) for (const f of pushed) f(v);
						else if (v.ok) waiting.get(v.id)?.resolve(v.data);
						else waiting.get(v.id)?.reject(Object.assign(new Error(v.error), { code: v.code, args: v.args }));
					}
				},
			},
		});
		const token = readFileSync(join(dir, "hostd/hostd.token"), "utf8").trim();
		socket.write(`${JSON.stringify({ hello: { token, client: "test", proto: 1 } })}\n`);
		await hello.promise;
		await call("push_wants", { caps: ["chat_run"] });
	});

	afterAll(() => {
		socket?.end();
		hostd?.kill();
		rmSync(dir, { recursive: true, force: true });
	});

	test("send, approve, answer, then the record read again and the copy kept for when hostd is away", async () => {
		const { conversation } = await call<{ conversation: string }>("chat_open", {
			agent: "claude",
			cwd: join(dir, "work"),
		});
		const store = memory();
		const chat = new Conversation(conversation, call, words, () => {}, store);
		pushed.push((raw) => chat.push(raw));
		await chat.open();
		expect(chat.turns).toEqual([]);
		// Opening reads the record: no engine was started.
		expect(existsSync(join(dir, "argv.log"))).toBe(false);

		await chat.send("go");
		await until("approval card", () => chat.asks.size === 1);
		const ask = [...chat.asks.values()][0]!;
		expect(ask.kind).toBe("approval");
		await chat.allow(ask.id, true);
		await until("turn end", () => chat.running === undefined);

		const shown = (c: Conversation) => c.turns.map((t) => viewTurn(t.turn, t.input, { keepOpen: true }));
		const [turn] = shown(chat);
		expect(turn!.blocks[0]).toMatchObject({ kind: "sent", sent: { text: "go" } });
		expect((turn!.blocks[0] as { sent: { state?: string } }).sent.state).toBeUndefined();
		// Done, and in under a second: such a turn has no "Worked for" line, so the phase is what says it.
		const phases = (c: Conversation) => c.turns.map((t) => t.turn?.phase);
		expect(phases(chat)).toEqual(["done"]);
		expect(turn!.live).toBeUndefined();
		expect(turn!.blocks.map((b) => b.kind)).toContain("approval");

		const again = new Conversation(conversation, call, words, () => {}, memory());
		await again.open();
		expect(shown(again).map((t) => t.blocks.map((b) => b.kind))).toEqual(
			shown(chat).map((t) => t.blocks.map((b) => b.kind)),
		);

		down = true;
		const away = new Conversation(conversation, call, words, () => {}, store);
		await away.open();
		down = false;
		expect(away.offline).toBe(true);
		expect(phases(away)).toEqual(["done"]);
		await away.open();
		expect(away.offline).toBe(false);
		expect(away.turns).toHaveLength(1);
	});

	/** A new conversation in its own folder, fed by hostd's pushes. */
	async function start(folder: string, files: Record<string, string> = {}) {
		const cwd = join(dir, folder);
		mkdirSync(cwd);
		for (const [name, text] of Object.entries(files)) writeFileSync(join(cwd, name), text);
		const { conversation } = await call<{ conversation: string }>("chat_open", { agent: "claude", cwd });
		const chat = new Conversation(conversation, call, words, () => {}, memory());
		pushed.push((raw) => chat.push(raw));
		await chat.open();
		return chat;
	}

	test("stop ends the turn, and what was queued waits", async () => {
		const chat = await start("stop", { recording: "stop" });
		await chat.send("go");
		await chat.send("next");
		expect(chat.queue.map((q) => q.text)).toEqual(["next"]);
		await until("approval card", () => chat.asks.size === 1);
		await chat.allow([...chat.asks.keys()][0]!, true);
		await chat.stop();
		// hostd says the queue waits after it says the turn ended.
		await until("queue paused", () => chat.paused);
		expect(chat.running).toBeUndefined();
		expect(viewTurn(chat.turns[0]!.turn, chat.turns[0]!.input).header?.state).toBe("stopped");
		await chat.requeue([]);
		expect(chat.queue).toEqual([]);
	});

	test("an untrusted folder starts nothing until the person says yes, and no takes the words back", async () => {
		const mcp = JSON.stringify({ mcpServers: { local: { command: "./server" } } });
		const chat = await start("trust", { ".mcp.json": mcp });
		await chat.send("go");
		let view = viewTurn(chat.turns[0]!.turn, chat.turns[0]!.input);
		expect(view.blocks.map((b) => b.kind)).toContain("trust");
		expect(view.live).toBeUndefined();
		expect(chat.running).toBeUndefined();
		expect((await chat.trust(false))?.text).toBe("go");
		expect(chat.turns).toEqual([]);

		await chat.send("go");
		await chat.trust(true);
		await until("approval card", () => chat.asks.size === 1);
		view = viewTurn(chat.turns[0]!.turn, chat.turns[0]!.input);
		expect(view.blocks.map((b) => b.kind)).not.toContain("trust");
	});

	test("the draft is kept by hostd, and a released chat takes the session back on the next send", async () => {
		const chat = await start("release");
		await chat.keepDraft("half a thought", []);
		const again = new Conversation(chat.id, call, words, () => {}, memory());
		await again.open();
		expect(again.draft?.text).toBe("half a thought");

		const release = await chat.release();
		expect(release.argv.length).toBeGreaterThan(0);
		await chat.send("go");
		await until("approval card", () => chat.asks.size === 1);
		expect(chat.released).toBe(false);
	});
});
