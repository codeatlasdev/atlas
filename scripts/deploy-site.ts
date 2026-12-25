// Build site/ and deploy it to Cloudflare Pages (project atlas-site, https://atlas.codeatlas.com.br).
//   bun scripts/deploy-site.ts                  production (branch main), then the live files are checked
//   bun scripts/deploy-site.ts --branch x       preview deployment
//   bun scripts/deploy-site.ts --dry-run        build and verify, deploy nothing (needs no credentials)
//   --json                                      one object on stdout: { ok, branch, deployed, missing, live, error }
// Needs CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID to deploy; the token is never printed.
//
// Nothing is deployed unless every file of site/public/media/manifest.json is in the built site with its hash: the
// media is not in git, and a deploy from a checkout without it once removed the film from the live site.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { get, manifest, sha256, SITE_URL } from "./lib/media";
import { which } from "./lib/proc";

const root = resolve(import.meta.dir, "..");
const site = join(root, "site");
/** Served from the site and not versioned by git alone: what people pipe into a shell. */
const INSTALLERS = ["install.sh", "install.ps1"];

type Live = { path: string; status: number; ok: boolean };
const report = { ok: false, branch: "main", deployed: false, missing: [] as string[], live: [] as Live[], error: "" };
let dryRun = false;
let json = false;

function finish(code: number, error = ""): never {
  report.ok = code === 0;
  report.error = error;
  if (json) console.log(JSON.stringify(report));
  if (error) console.error(error);
  process.exit(code);
}

const args = process.argv.slice(2);
json = args.includes("--json");
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--dry-run") dryRun = true;
  else if (args[i] === "--branch" && args[i + 1]) report.branch = args[++i]!;
  else if (args[i] !== "--json") finish(2, "usage: bun scripts/deploy-site.ts [--dry-run] [--json] [--branch NAME]");
}
if (!dryRun)
  for (const name of ["CLOUDFLARE_API_TOKEN", "CLOUDFLARE_ACCOUNT_ID"]) if (!process.env[name]) finish(1, `${name} is not set`);

/** Runs a step in site/; its output never touches the `--json` object on stdout. */
function step(cmd: string[]) {
  const p = Bun.spawnSync([which(cmd[0]!) ?? cmd[0]!, ...cmd.slice(1)], { cwd: site, env: process.env, stdio: ["inherit", json ? 2 : "inherit", "inherit"] });
  if (p.exitCode !== 0) finish(p.exitCode ?? 1, `${cmd.join(" ")} failed`);
}
step(["bun", "install", "--frozen-lockfile"]);
step(["bun", "run", "build"]);

function built(path: string): string {
  try {
    return sha256(readFileSync(join(site, "dist", path)));
  } catch {
    return "";
  }
}
const media = manifest(root);
report.missing = Object.entries(media)
  .filter(([file, expected]) => built(`media/${file}`) !== expected.sha256)
  .map(([file]) => file);
if (report.missing.length)
  finish(
    1,
    `not deploying: the built site lacks ${report.missing.length} media file(s), or holds another version of them:\n  ${report.missing.join("\n  ")}\nFetch them, then deploy again: bun scripts/fetch-media.ts`,
  );

const deploy = ["npx", "-y", "wrangler@4.129.0", "pages", "deploy", "dist", "--project-name", "atlas-site", "--branch", report.branch, "--commit-dirty=true"];
if (dryRun) {
  console.error(`dry run: ${Object.keys(media).length} media files verified; would run: ${deploy.join(" ")}`);
  finish(0);
}
// wrangler picks up site/functions/ (Pages Functions) and site/dist/_headers automatically.
step(deploy);
report.deployed = true;
if (report.branch !== "main") finish(0);

const expected = [
  ...Object.entries(media).map(([file, m]) => ({ path: `/media/${file}`, hash: m.sha256 })),
  ...INSTALLERS.map((file) => ({ path: `/${file}`, hash: built(file) })),
];
const delay = Number(process.env.SITE_CHECK_DELAY_MS || 5000);
report.live = await Promise.all(
  expected.map(async ({ path, hash }): Promise<Live> => {
    // The `?v=` is what the pages ask for (media is cached for 30 days), and it gets past an edge copy of the old file.
    // A deploy takes a moment to be everywhere: a wrong answer is asked again.
    for (let attempt = 1; ; attempt++) {
      const { status, body } = await get(`${SITE_URL()}${path}?v=${hash.slice(0, 10)}`);
      const ok = !!body && sha256(body) === hash;
      if (ok || attempt === 5) return { path, status, ok };
      await Bun.sleep(delay);
    }
  }),
);
const wrong = report.live.filter((l) => !l.ok);
if (wrong.length)
  finish(
    1,
    `DEPLOYED, BUT THE LIVE SITE IS WRONG (${SITE_URL()}):\n  ${wrong.map((l) => `${l.path}: ${l.status === 200 ? "200 with another content" : l.status || "no answer"}`).join("\n  ")}`,
  );
console.error(`live: ${report.live.length} files answer with the deployed content`);
finish(0);
