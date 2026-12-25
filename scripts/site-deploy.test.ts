// The live site lost its film, loops and demo.gif for a week: a deploy ran from a checkout without the media (not in
// git), and fetch-media took only the live site as its source, so once lost they could not be fetched again.
// Here: a deploy refuses unless every file of site/public/media/manifest.json is in the build with its hash, the live
// site is checked afterwards, and fetching falls back to other sources and verifies what it gets.
// Nothing is deployed from a test: `npx` and `bun` are fakes on a PATH of their own, the sites are local servers.
import { afterEach, describe, expect, test } from "bun:test";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const dirs: string[] = [];
const servers: { stop(force: boolean): void }[] = [];
afterEach(() => {
	for (const s of servers.splice(0)) s.stop(true);
	for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

const sha = (body: string) => new Bun.CryptoHasher("sha256").update(body).digest("hex");
const MEDIA = { "film.mp4": "the film", "loop.webm": "a loop" };
const PAGES = { "install.sh": "#!/bin/sh\n", "install.ps1": "Write-Host\n" };
const published = () => ({ ...Object.fromEntries(Object.entries(MEDIA).map(([f, b]) => [`/media/${f}`, b])), ...Object.fromEntries(Object.entries(PAGES).map(([f, b]) => [`/${f}`, b])) });

/** A local site: the given paths, 404 for the rest. */
function site(files: Record<string, string>) {
	const server = Bun.serve({
		port: 0,
		fetch(request) {
			const body = files[new URL(request.url).pathname];
			return body === undefined ? new Response("<html>not found</html>", { status: 404 }) : new Response(body);
		},
	});
	servers.push(server);
	return `http://127.0.0.1:${server.port}`;
}
const DEAD = "http://127.0.0.1:1";

/** A checkout with the two scripts, a manifest of two videos, and `media` on disk. */
function checkout(media: Record<string, string> = MEDIA) {
	const root = mkdtempSync(join(tmpdir(), "site-deploy-"));
	dirs.push(root);
	const put = (path: string, body: string, mode?: number) => {
		mkdirSync(dirname(join(root, path)), { recursive: true });
		writeFileSync(join(root, path), body);
		if (mode) chmodSync(join(root, path), mode);
	};
	for (const f of ["deploy-site.ts", "fetch-media.ts", "lib/media.ts", "lib/proc.ts"]) {
		mkdirSync(dirname(join(root, "scripts", f)), { recursive: true });
		cpSync(join(import.meta.dir, f), join(root, "scripts", f));
	}
	const files = Object.fromEntries(Object.entries(MEDIA).map(([f, b]) => [f, { sha256: sha(b), bytes: b.length }]));
	put("site/public/media/manifest.json", JSON.stringify({ version: 1, files }));
	for (const [f, b] of Object.entries(media)) put(`site/public/media/${f}`, b);
	for (const [f, b] of Object.entries(PAGES)) put(`site/public/${f}`, b);
	// `bun run build` copies public/ to dist/, as Astro does for these files.
	put("bin/bun", `#!/bin/sh\n[ "$1 $2" = "run build" ] && { rm -rf dist; cp -R public dist; }\nexit 0\n`, 0o755);
	put("bin/npx", `#!/bin/sh\necho "npx $*" >> '${root}/npx.log'\necho "wrangler says hello"\n`, 0o755);

	/** Runs a script of the checkout. Async: the servers live in this process. */
	const run = async (script: string, args: string[] = [], env: Record<string, string> = {}) => {
		const p = Bun.spawn([process.execPath, join(root, "scripts", script), ...args], {
			env: {
				PATH: `${root}/bin:/usr/bin:/bin`,
				HOME: root,
				CLOUDFLARE_API_TOKEN: "t",
				CLOUDFLARE_ACCOUNT_ID: "a",
				SITE_URL: DEAD,
				MEDIA_PINNED_URL: DEAD,
				SITE_CHECK_DELAY_MS: "1",
				...env,
			},
			stdout: "pipe",
			stderr: "pipe",
		});
		const [out, err, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);
		const deploys = existsSync(join(root, "npx.log")) ? readFileSync(join(root, "npx.log"), "utf8").trim().split("\n") : [];
		return { code, out, err, deploys };
	};
	const read = (f: string) => (existsSync(join(root, "site/public/media", f)) ? readFileSync(join(root, "site/public/media", f), "utf8") : undefined);
	return { run, read };
}

// The fakes are sh scripts; deploys run from macOS and Linux.
describe.skipIf(process.platform === "win32")("deploy-site.ts", () => {
	test.each([
		["a missing file", { "film.mp4": MEDIA["film.mp4"] }, "loop.webm"],
		["a file with another hash", { ...MEDIA, "film.mp4": "an older cut" }, "film.mp4"],
	])("%s refuses the deploy, naming it and the command that fixes it", async (_case, media, file) => {
		const r = await checkout(media).run("deploy-site.ts");
		expect(r.code).toBe(1);
		expect(r.err).toContain(file);
		expect(r.err).toContain("bun scripts/fetch-media.ts");
		expect(r.deploys).toEqual([]);
	});

	test("--dry-run verifies the build and deploys nothing, with no credentials", async () => {
		const r = await checkout().run("deploy-site.ts", ["--dry-run", "--json"], { CLOUDFLARE_API_TOKEN: "", CLOUDFLARE_ACCOUNT_ID: "" });
		expect(r.code).toBe(0);
		expect(JSON.parse(r.out)).toMatchObject({ ok: true, deployed: false, branch: "main" });
		expect(r.deploys).toEqual([]);
	});

	test("an unknown argument stops it: a mistyped --dry-run must not deploy", async () => {
		const r = await checkout().run("deploy-site.ts", ["--dryrun"]);
		expect(r.code).toBe(2);
		expect(r.deploys).toEqual([]);
	});

	test("without credentials it stops before building", async () => {
		const r = await checkout().run("deploy-site.ts", [], { CLOUDFLARE_API_TOKEN: "" });
		expect(r.code).toBe(1);
		expect(r.err).toContain("CLOUDFLARE_API_TOKEN");
		expect(r.deploys).toEqual([]);
	});

	test("a production deploy uses the pinned wrangler and checks the live files; --json is one object", async () => {
		const r = await checkout().run("deploy-site.ts", ["--json"], { SITE_URL: site(published()) });
		expect(r.code).toBe(0);
		expect(r.deploys).toEqual(["npx -y wrangler@4.129.0 pages deploy dist --project-name atlas-site --branch main --commit-dirty=true"]);
		const report = JSON.parse(r.out);
		expect(report).toMatchObject({ ok: true, deployed: true });
		expect(report.live.map((l: { path: string }) => l.path).sort()).toEqual(["/install.ps1", "/install.sh", "/media/film.mp4", "/media/loop.webm"]);
	});

	test.each([
		["is missing", undefined, 404],
		["is stale", "an older cut", 200],
	])("fails loudly when a live file %s after the deploy", async (_case, body, status) => {
		const live: Record<string, string> = published();
		if (body === undefined) delete live["/media/film.mp4"];
		else live["/media/film.mp4"] = body;
		const r = await checkout().run("deploy-site.ts", [], { SITE_URL: site(live) });
		expect(r.code).toBe(1);
		expect(r.err).toContain("/media/film.mp4");
		expect(r.err).toContain(String(status));
	});

	test("a preview deploy does not judge the live site", async () => {
		const r = await checkout().run("deploy-site.ts", ["--branch", "x"]);
		expect(r.code).toBe(0);
		expect(r.deploys[0]).toContain("--branch x ");
	});
});

describe.skipIf(process.platform === "win32")("fetch-media.ts", () => {
	test("--check names what is missing or differs, and fetches nothing", async () => {
		const c = checkout({ "film.mp4": "truncated" });
		const r = await c.run("fetch-media.ts", ["--check"], { SITE_URL: site(published()) });
		expect(r.code).toBe(1);
		expect(r.err).toContain("film.mp4");
		expect(r.err).toContain("loop.webm");
		expect([c.read("film.mp4"), c.read("loop.webm")]).toEqual(["truncated", undefined]);
		expect((await checkout().run("fetch-media.ts", ["--check"])).code).toBe(0);
	});

	test("with the live site dead it gets the files from the pinned deployment", async () => {
		const c = checkout({});
		const r = await c.run("fetch-media.ts", [], { MEDIA_PINNED_URL: `${site(published())}/media` });
		expect(r.code).toBe(0);
		expect([c.read("film.mp4"), c.read("loop.webm")]).toEqual([MEDIA["film.mp4"], MEDIA["loop.webm"]]);
	});

	test("a download with another hash is refused and the next source is used", async () => {
		const c = checkout({});
		const r = await c.run("fetch-media.ts", [], {
			MEDIA_BASE_URL: `${site({ "/media/film.mp4": "not the film", "/media/loop.webm": MEDIA["loop.webm"] })}/media`,
			SITE_URL: site(published()),
		});
		expect(r.code).toBe(0);
		expect(c.read("film.mp4")).toBe(MEDIA["film.mp4"]);
	});

	test("a local file with another hash is fetched again", async () => {
		const c = checkout({ ...MEDIA, "film.mp4": "truncated" });
		const r = await c.run("fetch-media.ts", [], { SITE_URL: site(published()) });
		expect(r.code).toBe(0);
		expect(c.read("film.mp4")).toBe(MEDIA["film.mp4"]);
	});

	test("when no source has it, it fails naming the file and writes nothing wrong; the other files still arrive", async () => {
		const c = checkout({});
		const r = await c.run("fetch-media.ts", [], { SITE_URL: site({ "/media/loop.webm": MEDIA["loop.webm"], "/media/film.mp4": "wrong" }) });
		expect(r.code).toBe(1);
		expect(r.err).toContain("film.mp4");
		expect(c.read("film.mp4")).toBeUndefined();
		expect(c.read("loop.webm")).toBe(MEDIA["loop.webm"]);
	});
});
