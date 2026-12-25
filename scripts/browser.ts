// `bun scripts/browser.ts`: download the pinned browser (crates/atlas-host/src/crew/capture/browser.json) for this
// machine, check it against the pinned sha256 and unpack it into ~/.cache/atlas-browser/<version>/browser. The real
// capture tests and the repo's scripts that start a Chromium use it. A second run does nothing.

import { existsSync, mkdirSync, mkdtempSync, renameSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import pin from "../crates/atlas-host/src/crew/capture/browser.json" with { type: "json" };

/** The folder of the pinned browser: `chrome-headless-shell` is in it once downloaded. */
export function browserDir(home: string): string {
	return join(home, ".cache/atlas-browser", pin.version, "browser");
}

const PLATFORMS: Record<string, string> = { "linux-x64": "linux64", "linux-arm64": "linux-arm64", "darwin-arm64": "mac-arm64" };

async function main() {
	const to = browserDir(homedir());
	if (existsSync(join(to, "chrome-headless-shell"))) return console.log(to);
	const platform = PLATFORMS[`${process.platform}-${process.arch}`];
	const sha256 = pin.sha256[platform as keyof typeof pin.sha256];
	if (!sha256) throw new Error(`no pinned browser for ${process.platform} ${process.arch}`);
	const url = `https://storage.googleapis.com/chrome-for-testing-public/${pin.version}/${platform}/chrome-headless-shell-${platform}.zip`;
	const answer = await fetch(url);
	if (!answer.ok) throw new Error(`${url}: ${answer.status}`);
	const zip = await answer.bytes();
	const got = new Bun.CryptoHasher("sha256").update(zip).digest("hex");
	if (got !== sha256) throw new Error(`${url}: sha256 ${got}, pinned ${sha256}`);
	mkdirSync(dirname(to), { recursive: true });
	const scratch = mkdtempSync(join(dirname(to), ".download-"));
	try {
		await Bun.write(join(scratch, "browser.zip"), zip);
		const unzip = Bun.spawnSync(["unzip", "-q", "browser.zip"], { cwd: scratch, stderr: "inherit" });
		if (!unzip.success) throw new Error("unzip failed");
		renameSync(join(scratch, `chrome-headless-shell-${platform}`), to);
	} finally {
		rmSync(scratch, { recursive: true, force: true });
	}
	console.log(to);
}

if (import.meta.main) await main();
