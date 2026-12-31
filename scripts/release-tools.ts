// The cargo tools a release job uses, downloaded as the binary their project publishes and pinned by sha256. Compiling
// them took 4 to 6 minutes of every job, on every release, and `cargo install` took whatever version was newest that day.
// Usage: bun scripts/release-tools.ts <tool>...    installs into cargo's bin directory (--dir <dir>: another one)
//        bun scripts/release-tools.ts --pins <tool> <version>   the lines to paste here for a new version
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { must } from "./lib/proc";
import { TAURI_CLI_VERSION } from "./setup";

interface Tool {
  version: string;
  repo: string;
  tag: string;
  /** Archive and its sha256, by `${process.platform}-${process.arch}` of the machine that builds. */
  assets: Record<string, [name: string, sha256: string]>;
}

export const TOOLS: Record<string, Tool> = {
  "cargo-tauri": {
    version: "2.12.6",
    repo: "tauri-apps/tauri",
    tag: "tauri-cli-v",
    assets: {
      "darwin-arm64": ["cargo-tauri-aarch64-apple-darwin.zip", "1c71c48a9aea9616a857c92bab63bc9bce113e348929493ba0bbaa4d3f4ce4c3"],
      "linux-x64": ["cargo-tauri-x86_64-unknown-linux-gnu.tgz", "057983293b14d88b29331f96b2e57ce9780f887e7a0b76e255844924f83118dc"],
    },
  },
  "cargo-cyclonedx": {
    version: "0.5.10",
    repo: "CycloneDX/cyclonedx-rust-cargo",
    tag: "cargo-cyclonedx-",
    assets: {
      "darwin-arm64": ["cargo-cyclonedx-aarch64-apple-darwin.tar.xz", "4c39e13494d51c9d7f63e2923e7afdb5648a7a806a9ed7684dbe3786d2e2d1da"],
    },
  },
  "cargo-xwin": {
    version: "0.25.0",
    repo: "rust-cross/cargo-xwin",
    tag: "v",
    assets: {
      "linux-x64": ["cargo-xwin-v0.25.0.x86_64-unknown-linux-musl.tar.gz", "0f09f9df77889309550cf868f38172b3adc103f6509078c1130c145fc3016a85"],
    },
  },
};

export const sha256 = (bytes: ArrayBuffer | Uint8Array) => new Bun.CryptoHasher("sha256").update(bytes).digest("hex");

/** The one archive of `tool` for this machine, or why there is none. */
export function assetOf(tool: string, host = `${process.platform}-${process.arch}`) {
  const t = TOOLS[tool];
  if (!t) throw new Error(`unknown tool ${tool}: ${Object.keys(TOOLS).join(", ")}`);
  if (tool === "cargo-tauri" && t.version !== TAURI_CLI_VERSION)
    throw new Error(`scripts/setup.ts pins tauri-cli ${TAURI_CLI_VERSION}, the checksums here are of ${t.version}: bun scripts/release-tools.ts --pins cargo-tauri ${TAURI_CLI_VERSION}`);
  const asset = t.assets[host];
  if (!asset) throw new Error(`${tool} ${t.version} has no pinned binary for ${host}`);
  return { url: `https://github.com/${t.repo}/releases/download/${t.tag}${t.version}/${asset[0]}`, name: asset[0], sha: asset[1] };
}

/** Unpacks an archive whose bytes match `sha` and puts its `bin` into `dir`. */
export function unpack(bytes: Uint8Array, archive: string, sha: string, bin: string, dir: string) {
  const got = sha256(bytes);
  if (got !== sha) throw new Error(`${archive}: sha256 is ${got}, pinned ${sha}`);
  mkdirSync(dir, { recursive: true });
  const tmp = mkdtempSync(join(tmpdir(), "release-tool-"));
  try {
    writeFileSync(join(tmp, archive), bytes);
    must(["tar", "xf", archive], { cwd: tmp }); // macOS's tar reads a .zip too
    const [found] = new Bun.Glob(`**/${bin}`).scanSync({ cwd: tmp });
    if (!found) throw new Error(`${archive} holds no ${bin}`);
    const target = join(dir, bin);
    copyFileSync(join(tmp, found), `${target}.new`);
    chmodSync(`${target}.new`, 0o755);
    renameSync(`${target}.new`, target);
    return target;
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

async function pins(tool: string, version: string) {
  const t = TOOLS[tool];
  if (!t || !version) throw new Error("usage: bun scripts/release-tools.ts --pins <tool> <version>");
  const r = await fetch(`https://api.github.com/repos/${t.repo}/releases/tags/${t.tag}${version}`);
  if (!r.ok) throw new Error(`${t.repo} has no release ${t.tag}${version} (${r.status})`);
  const { assets } = (await r.json()) as { assets: { name: string; digest: string | null }[] };
  for (const [host, [name]] of Object.entries(t.assets)) {
    const next = name.replaceAll(t.version, version);
    console.log(`"${host}": ["${next}", "${assets.find((a) => a.name === next)?.digest?.replace("sha256:", "") ?? "MISSING"}"],`);
  }
}

async function main(args: string[]) {
  if (args[0] === "--pins") return pins(args[1] ?? "", args[2] ?? "");
  const at = args.indexOf("--dir");
  const dir = at < 0 ? join(process.env.CARGO_HOME || join(homedir(), ".cargo"), "bin") : args.splice(at, 2)[1]!;
  if (!args.length) throw new Error(`usage: bun scripts/release-tools.ts <${Object.keys(TOOLS).join("|")}>...`);
  await Promise.all(
    args.map(async (tool) => {
      const { url, name, sha } = assetOf(tool);
      const r = await fetch(url, { signal: AbortSignal.timeout(120_000) });
      if (!r.ok) throw new Error(`${url}: ${r.status}`);
      console.log(`✓ ${unpack(new Uint8Array(await r.arrayBuffer()), name, sha, tool, dir)} (${TOOLS[tool]!.version})`);
    }),
  );
}

if (import.meta.main)
  await main(process.argv.slice(2)).catch((e) => {
    console.error(`release-tools: ${e instanceof Error ? e.message : String(e)}`);
    process.exit(1);
  });
