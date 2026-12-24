// The check that guards a release has to fail: a stand-in app drives the real script.
import { expect, test } from "bun:test";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const script = join(import.meta.dir, "first-run-check.ts");

/** An "app" that installs a CLI whose `hostd --status` reports `status`, then stays up. */
function app(dir: string, status: { version: string; clients: number } | null): string {
	const cli = `#!/bin/sh
case "$1 $2" in
  "version ") echo "atlas 1.0.0" ;;
  "hostd --status") echo '${JSON.stringify(status)}' ;;
esac
`;
	const install = status
		? `mkdir -p "$HOME/.atlas/bin" && cat > "$HOME/.atlas/bin/atlas" <<'CLI'\n${cli}CLI\nchmod +x "$HOME/.atlas/bin/atlas"`
		: "";
	const path = join(dir, "atlas-desktop");
	writeFileSync(path, `#!/bin/sh\n${install}\nexec sleep 30\n`);
	chmodSync(path, 0o755);
	return path;
}

async function check(status: { version: string; clients: number } | null) {
	const dir = mkdtempSync(join(tmpdir(), "first-run-test-"));
	try {
		const timeout = status && status.clients > 1 ? "30" : "1";
		const p = Bun.spawn([process.execPath, script, app(dir, status), "--inside", "--json", "--timeout", timeout]);
		const report = JSON.parse(await new Response(p.stdout).text());
		return { exit: await p.exited, ok: report.ok, failure: report.failure?.code ?? null };
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

test.skipIf(process.platform === "win32")("passes only an app that is a client of a terminal host of its own version", async () => {
	const [connected, bare, alone, skewed] = await Promise.all([
		check({ version: "1.0.0", clients: 2 }),
		check(null),
		check({ version: "1.0.0", clients: 1 }),
		check({ version: "0.9.0", clients: 2 }),
	]);
	expect(connected).toEqual({ exit: 0, ok: true, failure: null });
	expect(bare).toEqual({ exit: 1, ok: false, failure: "no-cli" });
	expect(alone).toEqual({ exit: 1, ok: false, failure: "not-connected" });
	expect(skewed).toEqual({ exit: 1, ok: false, failure: "version-skew" });
});
