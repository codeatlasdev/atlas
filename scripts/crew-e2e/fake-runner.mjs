// A stand-in for the capture runner (`crates/atlas-host/src/crew/capture/runner.mjs`) in scripts/crew-e2e.sh. The server has
// no Playwright until step 12b of the script installs it (and replaces this file with the real runner), so this is what hostd
// starts as the crewmate (`node <capture runtime>/runner.mjs`, through the spawn helper) and what it learns of that process. It reads the spec on stdin like the real runner and reports one failed cell whose error
// is a probe of itself, short enough for the agent's reply: the uid it runs as, whether it can read another crewmate's
// `secrets.json` (the path is the url's, `/probe/<crewmate id>`), the memory cgroup it is in, what the spec asked for
// (`sandbox`, `firewalled`, the proxy's port), a page of its own server fetched through the proxy (the way the browser loads
// it) and the same server fetched directly (its chain drops loopback).
//
// With `/hold` in the url it also waits, once it has probed, for the file `go` in its own work folder: the checks of the script
// use that time to connect to this crewmate's proxy as another crewmate.
import { readFileSync, existsSync, writeFileSync } from "node:fs";
import net from "node:net";

const spec = JSON.parse(readFileSync(0, "utf8"));
const url = new URL(spec.url);
const [, , other] = url.pathname.split("/");
const probe = {};

probe.uid = process.getuid();
try {
	readFileSync(`/var/lib/atlas-crew/.atlas/crew/${other}/secrets.json`);
	probe.secrets = "READ";
} catch (e) {
	probe.secrets = e.code;
}
try {
	probe.cg = readFileSync("/proc/self/cgroup", "utf8").trim().split("/").pop();
} catch (e) {
	probe.cg = e.code;
}
probe.sb = spec.sandbox;
probe.fw = spec.firewalled;
probe.px = Number(new URL(spec.proxy).port);

/** Connect, send `request`, resolve with the first line of the answer, or what went wrong. */
function ask(host, port, request, ms) {
	return new Promise((resolve) => {
		const s = net.connect({ host, port });
		let got = "";
		const done = (v) => {
			s.destroy();
			resolve(v);
		};
		s.setTimeout(ms, () => done("timeout"));
		s.on("error", (e) => done(e.code));
		s.on("connect", () => s.write(request));
		s.on("data", (d) => {
			got += d;
			if (got.includes("\r\n")) done(got.split("\r\n")[0]);
		});
		s.on("end", () => done(got.split("\r\n")[0] || "empty"));
	});
}

const target = `http://127.0.0.1:${url.port}/`;
probe.proxied = await ask("127.0.0.1", probe.px, `GET ${target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n`, 4000);
probe.direct = await ask("127.0.0.1", Number(url.port), "GET / HTTP/1.1\r\nHost: x\r\n\r\n", 1500);

if (url.pathname.endsWith("/hold") || url.pathname.includes("/hold")) {
	// Tell the script where the proxy is, then wait for it to be done with it.
	const dir = spec.out_dir.replace(/\/\.atlas\/capture\/[^/]*$/, "");
	writeFileSync(`${dir}/e2e-capture-hold`, String(probe.px));
	for (let i = 0; i < 100 && !existsSync(`${dir}/e2e-capture-go`); i++) await new Promise((r) => setTimeout(r, 200));
}

if (url.pathname.endsWith("/slow")) {
	// The capture limit's check: when this runner started and ended, in the crewmate's work folder.
	const { appendFileSync } = await import("node:fs");
	const dir = spec.out_dir.replace(/\/\.atlas\/capture\/[^/]*$/, "");
	appendFileSync(`${dir}/e2e-capture-times`, `${Date.now()} S\n`);
	await new Promise((r) => setTimeout(r, 3000));
	appendFileSync(`${dir}/e2e-capture-times`, `${Date.now()} E\n`);
}

const error = "P " + Object.entries(probe).map(([k, v]) => `${k}=${v}`).join(" ");
process.stderr.write("a browser's warning, on stderr: the helper merges it into the output\n");
process.stdout.write(
	`\n${JSON.stringify({ shots: spec.engines.flatMap((engine) => spec.widths.flatMap((width) => spec.themes.map((theme) => ({ engine, width, theme, error })))), sandbox: {} })}\n`,
);
