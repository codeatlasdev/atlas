// Soak of the headless runner: noisy services restarted over and over, several runner starts and stops. The runner's
// memory and file descriptors must stay flat, and nothing may survive `atlas down`. About a minute.
//
//   bun scripts/runner-soak.ts [--atlas <binary>] [--rounds 3] [--restarts 10]
//
// Everything happens in a temporary project under a temporary HOME. Only the processes it started are signalled, by pid.
import { mkdtempSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";

const { values } = parseArgs({
	options: {
		atlas: { type: "string", default: "atlas" },
		rounds: { type: "string", default: "3" },
		restarts: { type: "string", default: "10" },
	},
});
const atlas = values.atlas;
const rounds = Number(values.rounds);
const restarts = Number(values.restarts);
const services = ["alpha", "beta", "gamma"];

const root = realpathSync(mkdtempSync(join(tmpdir(), "atlas-soak-")));
const project = join(root, "project");
const env = { ...process.env, HOME: join(root, "home"), ATLAS_LANG: "en" };
Bun.spawnSync(["mkdir", "-p", project, env.HOME]);
// The marker is in every service's command line, so a survivor is found without matching anyone else's process.
const noisy = `while :; do seq 1 500; sleep 0.1; done # ${root}`;
writeFileSync(
	join(project, "atlas.yaml"),
	`name: soak\nservices:\n${services.map((s) => `  ${s}:\n    command: ${JSON.stringify(noisy)}\n`).join("")}`,
);

const out = (cmd: string[]) => Bun.spawnSync(cmd, { env }).stdout.toString();
const fds = (pid: number) =>
	process.platform === "linux"
		? readdirSync(`/proc/${pid}/fd`).length
		: out(["lsof", "-n", "-P", "-p", String(pid)]).trim().split("\n").length - 1;
const survivors = () =>
	out(["ps", "-axww", "-o", "pid=,command="])
		.split("\n")
		.filter((line) => line.includes(root))
		.map((line) => Number(line.trim().split(" ")[0]));

async function until(what: string, done: () => boolean, ms = 15_000) {
	const end = Date.now() + ms;
	while (!done()) {
		if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
		await Bun.sleep(100);
	}
}

/** `work`, or an error naming it: a runner that stops answering must say where, not hang the soak. */
async function within<T>(what: string, work: Promise<T>, ms = 30_000): Promise<T> {
	const late = Promise.withResolvers<never>();
	const timer = setTimeout(() => late.reject(new Error(`no answer in ${ms / 1000} s: ${what}`)), ms);
	try {
		return await Promise.race([work, late.promise]);
	} finally {
		clearTimeout(timer);
	}
}

/** One MCP session; `restart` resolves once the runner answered. */
function mcp() {
	const child = Bun.spawn([atlas, "mcp", "-d", project], { env, stdin: "pipe", stdout: "pipe", stderr: "ignore" });
	const reader = child.stdout.pipeThrough(new TextDecoderStream()).getReader();
	let buffer = "";
	let id = 0;
	const call = async (method: string, params: unknown) => {
		const want = ++id;
		child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: want, method, params })}\n`);
		child.stdin.flush();
		for (;;) {
			const at = buffer.indexOf("\n");
			if (at < 0) {
				const { value, done } = await reader.read();
				if (done) throw new Error("atlas mcp ended");
				buffer += value;
				continue;
			}
			const reply = JSON.parse(buffer.slice(0, at));
			buffer = buffer.slice(at + 1);
			if (reply.id !== want) continue;
			if (reply.error || reply.result?.isError) throw new Error(`${method}: ${JSON.stringify(reply)}`);
			return reply.result;
		}
	};
	return { child, call };
}

const samples: { round: number; restart: number; rss: number; fds: number }[] = [];
let runner: Bun.Subprocess | undefined;
let failures: string[] = [];
const started = Date.now();
try {
	for (let round = 1; round <= rounds; round++) {
		runner = Bun.spawn([atlas, "dev", "--headless", "-d", project], { env, stdout: "ignore", stderr: "ignore" });
		await until("the services", () => survivors().length > services.length);
		const client = mcp();
		await client.call("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "soak" } });
		for (let restart = 1; restart <= restarts; restart++) {
			for (const service of services) {
				await within(
					`round ${round}, restart ${restart} of ${service}`,
					client.call("tools/call", { name: "atlas_restart_service", arguments: { service } }),
				);
			}
			// The last third is judged at rest: a service being replaced holds its old pipes a moment longer on a busy machine.
			await Bun.sleep(300);
			if (restart > restarts - Math.floor(restarts / 3)) {
				const end = Date.now() + 5000;
				while (Date.now() < end && fds(runner.pid) > samples.find((x) => x.round === round)!.fds) await Bun.sleep(200);
			}
			const rss = Number(out(["ps", "-o", "rss=", "-p", String(runner.pid)]).trim()) / 1024;
			samples.push({ round, restart, rss, fds: fds(runner.pid) });
		}
		client.child.kill();
		await client.child.exited;
		Bun.spawnSync([atlas, "down", "-d", project], { env });
		await Promise.race([runner.exited, Bun.sleep(15_000)]);
		if (runner.exitCode === null && runner.signalCode === null) failures.push(`round ${round}: the runner stayed up`);
		await Bun.sleep(500);
		const left = survivors();
		if (left.length) failures.push(`round ${round}: ${left.length} processes survived atlas down`);
	}
} finally {
	runner?.kill();
	for (const pid of survivors()) process.kill(pid, "SIGKILL");
	rmSync(root, { recursive: true, force: true });
}

// Each round is a new runner: compare the end of a round with its own start.
for (let round = 1; round <= rounds; round++) {
	const of = samples.filter((s) => s.round === round);
	const third = Math.max(1, Math.floor(of.length / 3));
	const median = (list: number[]) => list.toSorted((a, b) => a - b)[Math.floor(list.length / 2)];
	const early = of.slice(0, third);
	const late = of.slice(-third);
	const [rss0, rss1] = [median(early.map((s) => s.rss)), median(late.map((s) => s.rss))];
	const [fd0, fd1] = [median(early.map((s) => s.fds)), median(late.map((s) => s.fds))];
	console.log(`round ${round}: RSS ${rss0.toFixed(1)} -> ${rss1.toFixed(1)} MB, fds ${fd0} -> ${fd1}`);
	if (rss1 > rss0 * 1.2 + 10) failures.push(`round ${round}: memory grew`);
	if (fd1 > fd0 + 3) failures.push(`round ${round}: file descriptors grew`);
}
console.log(`${rounds} starts, ${samples.length * services.length} service restarts, ${((Date.now() - started) / 1000).toFixed(0)} s`);
for (const f of failures) console.log(`FAIL ${f}`);
process.exit(failures.length ? 1 : 0);
