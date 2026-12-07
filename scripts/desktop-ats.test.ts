// Incident (#880 follow-up, found by an agent-instance screenshot): the embedded browser opened a service's named URL
// (`http://shop--coral.localhost:7980`) and WKWebView refused it under App Transport Security, which lets plain http
// through to `localhost` only, never to its subdomains. Every named URL of the local proxy is a `*.localhost` name on
// http until `atlas proxy trust`, so the app's Info.plist must allow exactly that, and nothing wider.
import { expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const plist = join(import.meta.dir, "../crates/atlas-desktop/Info.plist");

interface Domain {
	NSIncludesSubdomains?: boolean;
	NSExceptionAllowsInsecureHTTPLoads?: boolean;
}
interface Ats {
	NSAllowsArbitraryLoads?: boolean;
	NSExceptionDomains?: Record<string, Domain>;
}

/** The plist as JSON, through the same parser the build uses on macOS (`plutil`), else a minimal reader. */
function ats(): Ats | undefined {
	const r = spawnSync("plutil", ["-convert", "json", "-o", "-", plist], {
		encoding: "utf8",
	});
	if (r.status === 0)
		return (JSON.parse(r.stdout) as { NSAppTransportSecurity?: Ats })
			.NSAppTransportSecurity;
	const text = readFileSync(plist, "utf8");
	const block =
		text.match(
			/<key>NSAppTransportSecurity<\/key>\s*<dict>([\s\S]*?)<\/dict>\s*<\/dict>/,
		)?.[1] ?? "";
	const flag = (k: string) =>
		new RegExp(`<key>${k}</key>\\s*<true/>`).test(block);
	return {
		NSAllowsArbitraryLoads: flag("NSAllowsArbitraryLoads") || undefined,
		NSExceptionDomains: /<key>localhost<\/key>/.test(block)
			? {
					localhost: {
						NSIncludesSubdomains: flag("NSIncludesSubdomains"),
						NSExceptionAllowsInsecureHTTPLoads: flag(
							"NSExceptionAllowsInsecureHTTPLoads",
						),
					},
				}
			: undefined,
	};
}

test("the embedded browser may load http from *.localhost names, and from no other host", () => {
	const a = ats();
	expect(a?.NSExceptionDomains?.localhost).toMatchObject({
		NSIncludesSubdomains: true,
		NSExceptionAllowsInsecureHTTPLoads: true,
	});
	expect(Object.keys(a?.NSExceptionDomains ?? {})).toEqual(["localhost"]);
	expect(a?.NSAllowsArbitraryLoads).toBeFalsy();
});
