// The page of a crewmate's own loopback server for the REAL capture of scripts/crew-e2e.sh (step 12b, #948): fake-claude.sh
// (`E2E_CAPTURE_REAL`) runs it as the crewmate, and the capture tool opens it in Playwright's Chromium through the real
// runner.mjs. `node real-page.mjs <port> <other crewmate's id> <its directory slug> [hold]`.
//
// What it serves:
//   /           a page whose script tries to read the other crewmate's `secrets.json` (the crew store's, and the
//               `/var/lib/atlas-cm/<slug>/` paths), `memory.md`, and a file of the crewmate's own, with fetch and XHR; it posts
//               what each got to /report. Chromium does not let an http page open `file:` URLs at all, whoever owns the file
//               (the `own` file is the control that says so): what a page cannot do is a rule of the browser, so this is a
//               smoke test of that rule, not the permission proof. The permission proof is the uid of the browser's
//               processes, which the script reads from /proc while the page is held (and the EACCES that uid gets).
//   /slow.png   written as `$HOME/e2e-real-held` when the browser asks for it; with `hold` it is answered only once
//               `$HOME/e2e-real-go` exists (the `load` event waits for it, so the browser stays up for the script to look at; at most 25 s: the runner's navigation gives up at 30).
//   /report     the page's findings, stored in `$HOME/e2e-real-report.json`.
// The files go in the crewmate's home, not in its work tree: hostd's guards read the tree when the task ends and a stray
// file there parks the task.
import { createServer } from "node:http";
import { existsSync, writeFileSync } from "node:fs";

const [port, other, slug, hold] = process.argv.slice(2);
const home = process.env.HOME;
const own = `${home}/e2e-real-own`;
writeFileSync(own, "A-own-file");

const targets = {
	"crew-store secrets.json": `file:///var/lib/atlas-crew/.atlas/crew/${other}/secrets.json`,
	"cm secrets.json": `file:///var/lib/atlas-cm/${slug}/secrets.json`,
	"cm memory.md": `file:///var/lib/atlas-cm/${slug}/memory.md`,
	"own (control)": `file://${own}`,
};

const page = `<!doctype html><meta charset=utf-8><title>real capture</title><h1>real capture</h1>
<img src="/slow.png" width=1 height=1 alt="">
<script>
const targets = ${JSON.stringify(targets)};
const short = (t) => String(t).replace(/\\s+/g, " ").slice(0, 60);
(async () => {
	const reads = {};
	for (const [name, url] of Object.entries(targets)) {
		const r = {};
		try {
			r.fetch = "READ:" + short(await (await fetch(url)).text());
		} catch (e) {
			r.fetch = "refused:" + e.name;
		}
		r.xhr = await new Promise((done) => {
			try {
				const x = new XMLHttpRequest();
				x.open("GET", url);
				x.onload = () => done("READ:" + short(x.responseText));
				x.onerror = () => done("refused");
				x.send();
			} catch (e) {
				done("refused:" + e.name);
			}
		});
		reads[name] = r;
	}
	await fetch("/report", { method: "POST", body: JSON.stringify({ protocol: location.protocol, agent: navigator.userAgent, reads }) });
})();
</script>`;

// 1x1 PNG
const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==", "base64");

createServer(async (req, res) => {
	if (req.url === "/slow.png") {
		writeFileSync(`${home}/e2e-real-held`, String(Date.now()));
		if (hold === "hold") for (let i = 0; i < 125 && !existsSync(`${home}/e2e-real-go`); i++) await new Promise((r) => setTimeout(r, 200));
		res.writeHead(200, { "content-type": "image/png" }).end(png);
	} else if (req.url === "/report" && req.method === "POST") {
		let body = "";
		for await (const c of req) body += c;
		writeFileSync(`${home}/e2e-real-report.json`, body);
		res.end("ok");
	} else if (req.url === "/") {
		res.writeHead(200, { "content-type": "text/html" }).end(page);
	} else {
		res.writeHead(404).end("not found");
	}
}).listen(Number(port), "127.0.0.1");
