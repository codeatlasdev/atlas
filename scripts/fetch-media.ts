// fetch-media.ts: download the heavy site media that is not kept in git into site/public/media/.
// site/public/media/manifest.json is the list, with the hash of every file: a file that is missing or has another hash
// is fetched, and nothing is written that does not match. Run it before building or deploying the site on a machine
// that does not have the files; `--force` fetches them all again.
//
// Usage: bun scripts/fetch-media.ts [--force | --check]
//   --check  download nothing: exit 1 naming each file that is missing or differs from the manifest
// Sources, in order: MEDIA_BASE_URL (when set), the live site, a pinned Pages deployment that holds everything
// (MEDIA_PINNED_URL replaces it). The live site alone is not enough: it is what a bad deploy overwrites.
import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { get, manifest, sha256, sources } from "./lib/media";

const root = resolve(import.meta.dir, "..");
const dest = join(root, "site/public/media");
const force = process.argv[2] === "--force";

function matches(path: string, hash: string): boolean {
  try {
    return sha256(readFileSync(path)) === hash;
  } catch {
    return false;
  }
}

if (process.argv[2] === "--check") {
  const wrong = Object.entries(manifest(root)).filter(([file, expected]) => !matches(join(dest, file), expected.sha256));
  for (const [file] of wrong) console.error(`missing or different: site/public/media/${file}`);
  process.exit(wrong.length ? 1 : 0);
}

mkdirSync(dest, { recursive: true });
let failed = 0;
for (const [file, expected] of Object.entries(manifest(root))) {
  const path = join(dest, file);
  if (!force && matches(path, expected.sha256)) {
    console.log(`have  ${file}`);
    continue;
  }
  const tried: string[] = [];
  let found = false;
  for (const source of sources()) {
    const url = `${source}/${file}`;
    const { status, body } = await get(url);
    if (body && sha256(body) === expected.sha256) {
      // A temp name, so an interrupted run never leaves a truncated file behind.
      writeFileSync(`${path}.part`, body);
      renameSync(`${path}.part`, path);
      console.log(`got   ${file}`);
      found = true;
      break;
    }
    tried.push(`${url}: ${body ? "another hash than the manifest's" : status || "no answer"}`);
  }
  if (!found) {
    console.error(`FAIL  ${file}\n  ${tried.join("\n  ")}`);
    failed = 1;
  }
}
process.exit(failed);
