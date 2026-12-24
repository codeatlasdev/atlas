/** A PATH entry whose `name` dies by `signal` on the argument `when` and is the real program otherwise. */
import { chmodSync, mkdtempSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";

export function killedOn(dir: string, name: string, when: string, before = "", signal = "KILL"): string {
	const bin = mkdtempSync(join(dir, "shim-"));
	const real = Bun.which(name)!;
	writeFileSync(join(bin, name), `#!/bin/sh\nfor a in "$@"; do if [ "$a" = "${when}" ]; then ${before}\nkill -${signal} $$; fi; done\nexec "${real}" "$@"\n`);
	chmodSync(join(bin, name), 0o755);
	return `${bin}${delimiter}${process.env.PATH}`;
}
