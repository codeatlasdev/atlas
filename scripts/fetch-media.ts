// fetch-media.ts: download the heavy site media that is not kept in git into site/public/media/.
// Idempotent: files that already exist (and are non-empty) are skipped; `--force` re-downloads.
// `bun run site:deploy` uploads site/dist, which is built from site/public, so run this first on any
// machine that has not built the site before, or the deployed site loses the film.
//
// Usage: bun scripts/fetch-media.ts [--force]
//   MEDIA_BASE_URL   where to download from (default: the live site, https://atlas.codeatlas.com.br/media)
import { mkdirSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const base = process.env.MEDIA_BASE_URL || "https://atlas.codeatlas.com.br/media";
const dest = resolve(import.meta.dir, "..", "site/public/media");
const force = process.argv[2] === "--force";

// Everything .gitignore excludes under site/public/media (keep in sync with .gitignore).
const FILES = [
  "film.mp4", "film.webm", "film-vertical.mp4",
  "loop-agents.mp4", "loop-agents.webm", "loop-logs.mp4", "loop-logs.webm",
  "loop-mcp.mp4", "loop-mcp.webm", "loop-panel.mp4", "loop-panel.webm",
  "loop-terminal.mp4", "loop-terminal.webm", "loop-tui.mp4", "loop-tui.webm",
  "loop-workspace.mp4", "loop-workspace.webm",
  "demo.gif",
];

/** The body of `url`, or null. A network error or a server that says "later" gets two more tries. */
async function get(url: string): Promise<Uint8Array | null> {
  for (let attempt = 1; ; attempt++) {
    try {
      const response = await fetch(url);
      if (response.ok) return await response.bytes();
      if (response.status < 500 && response.status !== 408 && response.status !== 429) return null;
    } catch {}
    if (attempt === 3) return null;
    await Bun.sleep(attempt * 1000);
  }
}

mkdirSync(dest, { recursive: true });
let failed = 0;
for (const file of FILES) {
  const path = join(dest, file);
  if (!force && (statSync(path, { throwIfNoEntry: false })?.size ?? 0) > 0) {
    console.log(`have  ${file}`);
    continue;
  }
  const body = await get(`${base}/${file}`);
  if (body) {
    // A temp name, so an interrupted run never leaves a truncated file behind.
    writeFileSync(`${path}.part`, body);
    renameSync(`${path}.part`, path);
    console.log(`got   ${file}`);
  } else {
    rmSync(`${path}.part`, { force: true });
    console.error(`FAIL  ${file} (${base}/${file})`);
    failed = 1;
  }
}
process.exit(failed);
