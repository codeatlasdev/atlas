// bun run mobile:client [--runs N] [--keep]
//
// Atlas Mobile's real client against a real `atlas hostd`, on this computer, with no emulator: the app's
// providers and its native iroh crate run in `flutter test` (apps/mobile/test_e2e/client_e2e_test.dart), which
// pairs, reads the agents list and measures how long each thing takes to reach the phone. Nothing of the
// person's Atlas, keys or screen is touched:
//
// - hostd runs in its own home under /tmp, with no relay, answering on loopback.
// - The chats are the real `claude` against a model API served here: no sign-in, no paid call. A message with
//   WAIT is never answered (the chat stays working), one with ASK makes a call claude holds for approval.
//
// ATLAS_BIN=<atlas> uses a binary already built; without it `cargo build -p atlas-cli` runs first.
import { $ } from "bun";
import {
	chmodSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { connect } from "node:net";
import { join } from "node:path";

const arg = (k: string, d: string) => {
	const i = process.argv.indexOf(`--${k}`);
	return i >= 0 ? (process.argv[i + 1] ?? d) : d;
};
const keep = process.argv.includes("--keep");
const runs = arg("runs", "20");
const root = join(import.meta.dir, "..");
const mobile = join(root, "apps/mobile");
const atlas = process.env.ATLAS_BIN ?? join(root, "target/debug/atlas");

const claude = Bun.which("claude");
if (!claude) throw new Error("claude is not installed");

const home = mkdtempSync("/tmp/atlas-client-");
const dir = join(home, "hostd");
const bin = join(home, "bin");
const work = join(home, "work");
for (const d of [dir, bin, work, join(home, ".config")]) mkdirSync(d, { recursive: true });

/** The model: words, a call to hold, or silence, by what the person last said. */
const api = Bun.serve({
	hostname: "127.0.0.1",
	port: 0,
	idleTimeout: 0,
	async fetch(req) {
		const url = new URL(req.url);
		if (url.pathname.includes("count_tokens")) return Response.json({ input_tokens: 1 });
		if (req.method !== "POST" || !url.pathname.startsWith("/v1/messages")) return Response.json({});
		const body = (await req.json()) as {
			model?: string;
			tools?: { name: string }[];
			messages?: { role: string; content: string | { type: string; text?: string }[] }[];
		};
		const agent = body.tools?.some((t) => t.name === "Bash") ?? false;
		const last = body.messages?.findLast((m) => m.role === "user");
		const blocks = typeof last?.content === "string" ? [{ type: "text", text: last.content }] : (last?.content ?? []);
		const said = blocks.map((b) => (b.type === "text" ? b.text : "")).join(" ");
		if (agent && said.includes("WAIT")) return new Response(new ReadableStream({}), { headers: { "content-type": "text/event-stream" } });
		const ask = agent && said.includes("ASK") && !blocks.some((b) => b.type === "tool_result");
		const events: [string, object][] = [
			["message_start", { message: { id: "msg_fake", type: "message", role: "assistant", model: body.model ?? "fake", content: [], stop_reason: null, usage: { input_tokens: 1, output_tokens: 1 } } }],
			["content_block_start", { index: 0, content_block: ask ? { type: "tool_use", id: "toolu_0", name: "Bash", input: {} } : { type: "text", text: "" } }],
			["content_block_delta", { index: 0, delta: ask ? { type: "input_json_delta", partial_json: JSON.stringify({ command: "touch asked" }) } : { type: "text_delta", text: "done" } }],
			["content_block_stop", { index: 0 }],
			["message_delta", { delta: { stop_reason: ask ? "tool_use" : "end_turn", stop_sequence: null }, usage: { output_tokens: 1 } }],
			["message_stop", {}],
		];
		return new Response(events.map(([type, data]) => `event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`).join(""), { headers: { "content-type": "text/event-stream" } });
	},
});

const url = `http://127.0.0.1:${api.port}`;
writeFileSync(join(bin, "claude"), `#!/bin/sh\nexport ANTHROPIC_API_KEY=sk-ant-not-a-real-key ANTHROPIC_BASE_URL='${url}' CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1\nexec '${claude}' "$@"\n`);
for (const engine of ["codex", "omp", "opencode"]) writeFileSync(join(bin, engine), "#!/bin/sh\nexit 1\n");
for (const engine of ["claude", "codex", "omp", "opencode"]) chmodSync(join(bin, engine), 0o755);
// Every login shell hostd may ask for the PATH finds the engines above first.
for (const rc of [".zshenv", ".zshrc", ".zprofile", ".profile", ".bash_profile", ".bashrc"])
	writeFileSync(join(home, rc), `export PATH="${bin}:$PATH"\n`);

const dead = "http://127.0.0.1:1";
/** Only what is named here: no key, token or agent marker of whoever runs it, and no network. */
const env = {
	HOME: home,
	SHELL: "/bin/sh",
	PATH: `${bin}:${process.env.PATH}`,
	TMPDIR: "/tmp",
	CLAUDE_CONFIG_DIR: join(home, ".claude"),
	XDG_CONFIG_HOME: join(home, ".config"),
	XDG_DATA_HOME: join(home, ".local/share"),
	XDG_STATE_HOME: join(home, ".local/state"),
	XDG_CACHE_HOME: join(home, ".cache"),
	NO_PROXY: "127.0.0.1,localhost",
	http_proxy: dead, https_proxy: dead, HTTP_PROXY: dead, HTTPS_PROXY: dead,
	ATLAS_HOSTD_DIR: dir,
	ATLAS_MOBILE_RELAY: "0",
	ATLAS_MOBILE_LOOPBACK: "1",
};

type Reply = { id?: number; ok: boolean; data?: any; error?: string };
let daemon: ReturnType<typeof Bun.spawn> | undefined;
let call: (cmd: string, args?: object) => Promise<any>;
let close = () => {};

async function start() {
	rmSync(join(dir, "hostd.sock"), { force: true });
	daemon = Bun.spawn([atlas, "hostd", "--dir", dir], { env, stdin: "ignore", stdout: "ignore", stderr: Bun.file(join(dir, "hostd.out")) });
	for (const end = Date.now() + 30_000; ; await Bun.sleep(20)) {
		if (Date.now() > end) throw new Error(`hostd did not start:\n${readFileSync(join(dir, "hostd.out"), "utf8")}`);
		if (!existsSync(join(dir, "hostd.sock")) || !existsSync(join(dir, "hostd.token"))) continue;
		const sock = connect(join(dir, "hostd.sock"));
		const up = await new Promise<boolean>((ok) => sock.once("connect", () => ok(true)).once("error", () => ok(false)));
		if (!up) continue;
		const waiting = new Map<number, (v: Reply) => void>();
		let buf = "";
		sock.on("data", (d) => {
			buf += d.toString();
			for (let nl = buf.indexOf("\n"); nl >= 0; nl = buf.indexOf("\n")) {
				const m: Reply = JSON.parse(buf.slice(0, nl));
				buf = buf.slice(nl + 1);
				if (typeof m.id === "number") waiting.get(m.id)?.(m);
			}
		});
		const token = readFileSync(join(dir, "hostd.token"), "utf8").trim();
		sock.write(`${JSON.stringify({ hello: { token, client: "desktop", proto: 2 } })}\n`);
		let id = 0;
		call = (cmd, args = {}) =>
			new Promise((ok, fail) => {
				waiting.set(++id, (m) => (m.ok ? ok(m.data) : fail(new Error(`${cmd}: ${m.error}`))));
				sock.write(`${JSON.stringify({ id, cmd, args })}\n`);
			});
		close = () => sock.destroy();
		return;
	}
}

let sent = 0;
const say = (conversation: string, text: string) => call("chat_send", { conversation, client_id: `d${++sent}`, text });

/** What the test asks of the computer: everything the desktop would do to it. */
const actions: Record<string, (q: URLSearchParams) => Promise<object>> = {
	pair: async () => {
		let p = await call("mobile_pair_start");
		for (const end = Date.now() + 15_000; !p.addrs?.length; await Bun.sleep(100)) {
			if (Date.now() > end) throw new Error("hostd's pairing has no address");
			p = await call("mobile_pair_start");
		}
		const q = new URLSearchParams({ node: p.node_id, code: p.code, name: "client-e2e" });
		for (const a of p.addrs) q.append("addr", a);
		return { url: `atlas-mobile://pair?${q}` };
	},
	/** A chat made the way the desktop makes one: opened, then told. */
	chat: async (q) => {
		const { conversation } = await call("chat_open", { agent: "claude", cwd: work });
		const text = q.get("say");
		if (text) await say(conversation, text);
		return { id: conversation };
	},
	say: async (q) => (await say(q.get("chat")!, q.get("text")!), {}),
	interrupt: async (q) => (await call("chat_stop", { conversation: q.get("chat") }), {}),
	freeze: async () => (daemon!.kill("SIGSTOP"), {}),
	thaw: async () => (daemon!.kill("SIGCONT"), {}),
	stop: async () => {
		close();
		daemon!.kill("SIGTERM");
		await daemon!.exited;
		return {};
	},
	start: async () => (await start(), {}),
};
const control = Bun.serve({
	hostname: "127.0.0.1",
	port: 0,
	idleTimeout: 120,
	async fetch(req) {
		const u = new URL(req.url);
		try {
			return Response.json(await actions[u.pathname.slice(1)]!(u.searchParams));
		} catch (e) {
			return new Response(String(e), { status: 500 });
		}
	},
});

let status = 1;
try {
	if (!process.env.ATLAS_BIN) await $`cargo build -p atlas-cli`.cwd(root);
	const native = join(mobile, "native/target/debug/libatlas_mobile_native.dylib");
	await $`cargo build`.cwd(join(mobile, "native"));
	await $`bun ${join(root, "scripts/i18n/generate.ts")} --surface mobile`.quiet();
	await $`flutter pub get`.cwd(mobile).quiet();
	await start();
	const test = Bun.spawn(
		["flutter", "test", "test_e2e/client_e2e_test.dart", `--dart-define=CONTROL=http://127.0.0.1:${control.port}/`, `--dart-define=NATIVE_LIB=${native}`, `--dart-define=RUNS=${runs}`],
		{ cwd: mobile, stdout: "inherit", stderr: "inherit" },
	);
	status = await test.exited;
} finally {
	control.stop(true);
	api.stop(true);
	if (keep) console.log(`kept: ${home}`);
	else {
		await $`${atlas} hostd --stop --dir ${dir}`.env(env).quiet().nothrow();
		daemon?.kill("SIGKILL");
		rmSync(home, { recursive: true, force: true });
	}
}
process.exit(status);
