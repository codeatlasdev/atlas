// A fake engine that speaks recorded frames: argv is `<recording> <log folder> <the engine's own arguments…>`. A line of
// the recording that starts with ">" waits for that kind of frame on stdin and takes its ids; "!die" ends the process
// with an error; "!sleep <ms>" waits; "!wait <name>" waits for that file in the folder; "!exit <code>" says its last
// words and ends; "!trickle" prints what follows a few bytes at a time; every other line is printed. What it was
// started with, its pid and what it was sent is logged in the folder.
import { spawn } from "node:child_process";
import fs from "node:fs";
import readline from "node:readline";

const [recording, dir, ...argv] = process.argv.slice(2);
fs.appendFileSync(`${dir}/argv.log`, `${JSON.stringify(argv)}\n`);
fs.appendFileSync(`${dir}/started.log`, `${JSON.stringify(process.cwd())}\n`);
fs.appendFileSync(`${dir}/env.log`, `${JSON.stringify(process.env.ATLAS_CHAT_ID ?? null)}\n`);
fs.appendFileSync(`${dir}/pid.log`, `${process.pid}\n`);
let trickle = false;
const at = argv.findIndex((a) => a === "--session-id" || a === "--resume");
const session = at < 0 ? undefined : argv[at + 1];
const queue = [];
let wake;
let closed = false;
readline
  .createInterface({ input: process.stdin })
  .on("line", (l) => {
    fs.appendFileSync(`${dir}/in.log`, `${l}\n`);
    // opencode is given its words as they are, not a frame.
    if (l.startsWith("{")) queue.push(JSON.parse(l));
    wake?.();
  })
  .on("close", () => {
    closed = true;
    wake?.();
  });
const next = async () => {
  while (!queue.length) {
    if (closed) return null;
    await new Promise((r) => (wake = r));
  }
  return queue.shift();
};
// A conversation gone on with is opened by another name than a new one.
const opens = { "thread/resume": "thread/start", "session/load": "session/new", "session/resume": "session/new" };
const kind = (v) => `${v.type} ${v.request?.subtype} ${opens[v.method] ?? v.method}`;
const ids = new Map();
for (const line of fs.readFileSync(recording, "utf8").split("\n").filter(Boolean)) {
  if (line === "!die") {
    process.stderr.write("engine fell over\n");
    process.exit(1);
  }
  if (line.startsWith("!wait ")) {
    while (!fs.existsSync(`${dir}/${line.slice(6)}`)) await new Promise((r) => setTimeout(r, 10));
    continue;
  }
  if (line.startsWith("!exit ")) {
    process.stderr.write("last words\n");
    process.exit(Number(line.slice(6)));
  }
  if (line === "!trickle") {
    trickle = true;
    continue;
  }
  // It goes, and something it started keeps its stderr open.
  if (line === "!orphan") {
    const held = spawn("sleep", ["30"], { detached: true, stdio: ["ignore", "ignore", "inherit"] });
    // The test ends it: it is not of the engine's process group.
    fs.writeFileSync("orphan.pid", String(held.pid));
    held.unref();
    process.exit(1);
  }
  if (line.startsWith("!sleep ")) {
    await new Promise((r) => setTimeout(r, Number(line.slice(7))));
    continue;
  }
  // An engine that stops answering, and does not end when its stdin does.
  if (line === "!hang") {
    // Longer than any test waits, and not for ever: a test that is killed ends nothing.
    await new Promise((r) => setTimeout(r, 120_000));
    process.exit(0);
  }
  if (line.startsWith(">")) {
    const want = JSON.parse(line.slice(1));
    let got;
    do {
      got = await next();
      if (!got) process.exit(0);
    } while (kind(got) !== kind(want));
    if (want.type !== "extension_ui_response") {
      for (const k of ["id", "request_id", "uuid"]) if (want[k] && got[k]) ids.set(want[k], got[k]);
    }
    continue;
  }
  let out = line;
  for (const [was, is] of ids) out = out.replaceAll(`"${was}"`, `"${is}"`);
  if (session) out = out.replace(/"(session_id|sessionId)":"[^"]*"/g, `"$1":"${session}"`);
  if (!trickle) {
    process.stdout.write(`${out}\n`);
    continue;
  }
  const bytes = Buffer.from(`${out}\n`);
  for (let i = 0; i < bytes.length; i += 97) {
    process.stdout.write(bytes.subarray(i, i + 97));
    await new Promise((r) => setTimeout(r, 1));
  }
}
while (await next());
