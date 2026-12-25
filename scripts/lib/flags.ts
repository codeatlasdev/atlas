/** The flags of a script whose run is expensive: `--help` prints its usage, an unknown flag is refused. Without this a
 * typo, or an agent asking for `--help`, started the whole gate. */
import { readFileSync } from "node:fs";
import { type ParseArgsConfig, parseArgs } from "node:util";

export function checkFlags(script: string, args: string[], options: NonNullable<ParseArgsConfig["options"]>): void {
	// The usage is the script's own header comment.
	const usage = () => readFileSync(script, "utf8").split("\n").filter((_, i, all) => all.slice(0, i + 1).every((l) => l.startsWith("//"))).map((l) => l.slice(3)).join("\n");
	if (args.includes("--help") || args.includes("-h")) {
		console.log(usage());
		process.exit(0);
	}
	try {
		parseArgs({ args, options, strict: true, allowPositionals: false });
	} catch (e) {
		console.error(`✗ ${(e as Error).message}\n${usage().split("\n")[0]}`);
		process.exit(2);
	}
}
