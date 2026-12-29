// Throwaway: how the kit places a menu, one variant per CI job.
import { realpathSync } from "node:fs";
const file = realpathSync("node_modules/@codeatlasdev/ui") + "/dist/primitives/layer-anchor.js";
const variant = process.argv[2];
let s = await Bun.file(file).text();
const swap = (a: string, b: string) => {
	if (s.split(a).length !== 2) throw new Error(`not found once: ${a}`);
	s = s.replace(a, b);
};
if (variant === "js") swap('return (typeof CSS !== "undefined" &&', 'return (false && typeof CSS !== "undefined" &&');
if (variant === "nudge")
	swap(
		"const a = anchor.getBoundingClientRect();\n",
		'const a = anchor.getBoundingClientRect();\n            node.style.setProperty("position-anchor", "auto"); void node.offsetTop; node.style.setProperty("position-anchor", name);\n',
	);
await Bun.write(file, s);
console.log("variant", variant);
