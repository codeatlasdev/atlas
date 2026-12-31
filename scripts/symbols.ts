// Symbols of a release binary, and crash addresses resolved against them (#318).
//
//   bun scripts/symbols.ts extract <binary> <outdir>       copy the binary's debug info to <outdir>/<build-id>.debug
//   bun scripts/symbols.ts split <binary> <outdir>         extract, then take the debug info out of <binary> in place
//                                                          (objcopy --strip-debug --add-gnu-debuglink): what a release
//                                                          ships. Symbol names stay, file:line moves to the .debug file
//   bun scripts/symbols.ts verify-stripped <binary>...     exit 1 when a binary still carries debug info (ELF: .debug_*
//                                                          sections; Mach-O: a __DWARF segment; PE: .debug_* sections)
//   bun scripts/symbols.ts verify-dsym <binary>...         exit 1 unless <binary>.dSYM lies beside each binary and is of
//                                                          that very build (macOS: the same Mach-O UUID)
//   bun scripts/symbols.ts resolve <crash.toml> <symbols>  print one line per frame of a crash report:
//                                                          <frame> <function> <file:line>
//                                                          <symbols> is a directory of <build-id>.debug files (the
//                                                          release's symbol archive, unpacked) or one debug file
//
// Linux (ELF): `extract` uses objcopy, `resolve` addr2line (binutils). The file is named by the GNU build id, which
// `atlas version` prints as `build:` and every crash report carries as `build_id`, so a report finds its symbols
// without trusting a version string. macOS ships a .dSYM next to the binary (release.yml builds with
// split-debuginfo=packed) and Windows a .pdb; they are archived as they are, resolve them with `atos` / WinDbg.
//
// A frame is a return address: `resolve` looks up `frame - load_bias - 1` (the call instruction, not the next line).
import { mkdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { must, output } from "./lib/proc";

function die(message: string): never {
  console.error(`symbols: ${message}`);
  process.exit(2);
}
const isFile = (path: string) => statSync(path, { throwIfNoEntry: false })?.isFile() ?? false;
const buildId = (bin: string) => /^ *Build ID: *(.*)$/m.exec(output(["readelf", "-n", bin]))?.[1] ?? "";
const count = (text: string, pattern: RegExp) => text.split("\n").filter((l) => pattern.test(l)).length;

function extract(bin: string, out: string): string {
  if (!isFile(bin)) die(`not a file: ${bin}`);
  const id = buildId(bin);
  if (!id) die(`${bin} has no GNU build id (is it an ELF built by rustc/ld?)`);
  mkdirSync(out, { recursive: true });
  must(["objcopy", "--only-keep-debug", bin, `${out}/${id}.debug`]);
  return `${out}/${id}.debug`;
}

/** Debug sections a PE still has. */
function peDebugSections(data: Buffer): number {
  const pe = data.readUInt32LE(0x3c);
  const sections = data.readUInt16LE(pe + 6);
  const first = pe + 24 + data.readUInt16LE(pe + 20);
  let found = 0;
  for (let i = 0; i < sections; i++)
    if (data.toString("latin1", first + 40 * i, first + 40 * i + 6) === ".debug") found++;
  return found;
}

function verifyStripped(binaries: string[]): number {
  let bad = 0;
  for (const bin of binaries) {
    if (!isFile(bin)) die(`not a file: ${bin}`);
    const data = readFileSync(bin);
    const magic = data.toString("latin1", 0, 4);
    const found =
      magic === "\x7fELF" ? count(output(["readelf", "-S", bin]), /\.debug_(info|line|abbrev)/)
      : magic.startsWith("MZ") ? peDebugSections(data)
      : count(output(["otool", "-l", bin]), /segname __DWARF/);
    if (found > 0) {
      console.error(`symbols: ${bin} still has debug info (${found} sections)`);
      bad = 1;
    } else console.log(`no debug info: ${bin} (${data.length} bytes)`);
  }
  return bad;
}

const uuids = (path: string) => [...output(["dwarfdump", "--uuid", path]).matchAll(/^UUID: (\S+)/gm)].map((m) => m[1]).sort().join(" ");

function verifyDsym(binaries: string[]): number {
  let bad = 0;
  for (const bin of binaries) {
    if (!isFile(bin)) die(`not a file: ${bin}`);
    const [built, symbols] = [uuids(bin), uuids(`${bin}.dSYM`)];
    if (built && built === symbols) {
      console.log(`symbols of ${bin}: ${symbols}`);
      continue;
    }
    console.error(`symbols: ${bin}.dSYM ${symbols ? `is of the build ${symbols}, not ${built}` : "holds no symbols (missing, or a link to a directory that is not here)"}`);
    bad = 1;
  }
  return bad;
}

function resolve(report: string, symbols: string) {
  if (!isFile(report)) die(`not a file: ${report}`);
  const text = readFileSync(report, "utf8");
  const field = (key: string) => new RegExp(`^${key} = "(.*)"$`, "m").exec(text)?.[1] ?? "";
  const id = field("build_id");
  const bias = BigInt(field("load_bias") || 0);
  const frames = (/^frames = \[(.*)\]$/m.exec(text)?.[1] ?? "").replace(/[" ]/g, "").split(",").filter(Boolean);
  if (frames.length === 0) die(`${report} has no frames`);
  let file = symbols;
  if (statSync(symbols, { throwIfNoEntry: false })?.isDirectory()) {
    if (!id) die(`${report} has no build_id: give the .debug file itself`);
    file = join(symbols, `${id}.debug`);
    if (!isFile(file)) die(`no symbols for build ${id} in ${symbols} (the release's symbol archive has ${id}.debug)`);
  }
  for (const frame of frames) {
    const address = BigInt(frame) - bias - 1n; // a frame below the bias is not in the executable
    if (address < 0n) {
      console.log(`${frame} ?? ??:0`);
      continue;
    }
    // -f function, -C demangle: the innermost line is enough for a crash location
    const found = output(["addr2line", "-f", "-C", "-e", file, `0x${address.toString(16)}`]).replaceAll("\n", " ");
    console.log(`${frame} ${found || "?? ??:0"}`);
  }
}

const [command, ...args] = process.argv.slice(2);
if (command === "extract") {
  if (args.length !== 2) die("usage: symbols.ts extract <binary> <outdir>");
  console.log(extract(args[0]!, args[1]!));
} else if (command === "split") {
  if (args.length !== 2) die("usage: symbols.ts split <binary> <outdir>");
  const debug = extract(args[0]!, args[1]!);
  must(["objcopy", "--strip-debug", `--add-gnu-debuglink=${debug}`, args[0]!]);
  console.log(debug);
} else if (command === "verify-stripped") {
  if (args.length === 0) die("usage: symbols.ts verify-stripped <binary>...");
  process.exit(verifyStripped(args));
} else if (command === "verify-dsym") {
  if (args.length === 0) die("usage: symbols.ts verify-dsym <binary>...");
  process.exit(verifyDsym(args));
} else if (command === "resolve") {
  if (args.length !== 2) die("usage: symbols.ts resolve <crash.toml> <symbols dir | .debug file>");
  resolve(args[0]!, args[1]!);
} else die("usage: symbols.ts extract|split <binary> <outdir> | verify-stripped|verify-dsym <binary>... | resolve <crash.toml> <symbols>");
