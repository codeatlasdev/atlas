// Stands in for `atlas mcp --crewmate <id>` in a real-claude test: writes the env it was started with (the names the test asks
// for, argv[3..]) to the file named by argv[2] and answers an empty tool list, so the test can tell where each value came from.
// On Linux (`/proc`) and macOS (`ps -E`, which reads `KERN_PROCARGS2`) it also records `__ancestors`: the environment of every process
// above it (its parent chain up to init), so a test can tell what the engine and the wrappers between hold of it. On macOS the text is
// the command line followed by the environment (what `ps -E` prints): a test that looks for a name or a value in it reads both. When an ancestor was started with `--mcp-config <file>` (claude, which deletes the file
// when the turn ends) it also records that file as `__mcp_config`. Every start appends a line to `<argv[2]>.starts` (pid, ppid, the
// parent's command line, the time, and the server's own argv) and every end (stdin closed, a signal, exit) another with the time, so a
// test can tell how many times an engine started the server, from what, and when each one ended; a start also says whether the
// first name it was asked for (`argv[3]`) was in its environment (`has_first`, never the value). It lists one tool, `get_issue`,
// and answers a call to it with a text that names the pid of the start (and logs `response`), so a test can tell which start served
// a call.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import readline from "node:readline";

const now = () => Date.now();
const log = (o) => fs.appendFileSync(process.argv[2] + ".starts", JSON.stringify({ pid: process.pid, ms: now(), ...o }) + "\n");
const parentArgs = (() => {
  try {
    return execFileSync("ps", ["-o", "args=", "-p", String(process.ppid)], { encoding: "utf8" }).trim();
  } catch {
    return null;
  }
})();
log({ event: "start", ppid: process.ppid, parent: parentArgs, argv: process.argv.slice(1), has_first: process.env[process.argv[3]] !== undefined });
process.stdin.on("close", () => log({ event: "stdin_closed" }));
process.on("exit", (code) => log({ event: "exit", code }));
for (const sig of ["SIGTERM", "SIGHUP", "SIGINT"]) {
  process.on(sig, () => {
    log({ event: sig });
    process.exit(0);
  });
}

const seen = {};
for (const name of process.argv.slice(3)) seen[name] = process.env[name] ?? null;
try {
  // The engine may be above a wrapper or two (`atlas crew mcp-gate`, `secret exec`): look for its `--mcp-config` up the chain.
  let pid = process.ppid;
  for (let i = 0; i < 8 && pid > 1; i++) {
    const row = execFileSync("ps", ["-o", "ppid=,args=", "-p", String(pid)], { encoding: "utf8" }).trim();
    const config = row.match(/--mcp-config (\S+)/);
    if (config) {
      seen.__mcp_config = fs.readFileSync(config[1], "utf8");
      break;
    }
    pid = Number(row.split(/\s+/)[0]);
  }
} catch {}
if (fs.existsSync("/proc/self/stat")) {
  const ancestors = [];
  let pid = process.ppid;
  while (pid > 1) {
    const read = (f) => {
      try {
        return fs.readFileSync(`/proc/${pid}/${f}`, "latin1");
      } catch {
        return null;
      }
    };
    const stat = read("stat");
    if (stat === null) break;
    ancestors.push({ pid, comm: stat.slice(stat.indexOf("(") + 1, stat.lastIndexOf(")")), environ: read("environ") });
    pid = Number(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1]);
  }
  seen.__ancestors = ancestors;
}
if (process.platform === "darwin") {
  // The same walk on macOS: `ps -E` appends the environment block of a process of our own user to its command line.
  const ancestors = [];
  let pid = process.ppid;
  while (pid > 1) {
    try {
      const row = execFileSync("ps", ["-o", "ppid=,comm=", "-p", String(pid)], { encoding: "utf8" }).trim();
      const environ = execFileSync("ps", ["-wwE", "-o", "command=", "-p", String(pid)], { encoding: "utf8", maxBuffer: 64 << 20 });
      ancestors.push({ pid, comm: row.replace(/^\d+\s+/, ""), environ });
      pid = Number(row.split(/\s+/)[0]);
    } catch {
      break;
    }
  }
  seen.__ancestors = ancestors;
}
fs.writeFileSync(process.argv[2], JSON.stringify(seen));

const send = (o) => process.stdout.write(JSON.stringify(o) + "\n");
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  let m;
  try {
    m = JSON.parse(line);
  } catch {
    return;
  }
  log({ event: "request", method: m.method });
  if (m.method === "initialize") {
    send({
      jsonrpc: "2.0",
      id: m.id,
      result: {
        protocolVersion: m.params?.protocolVersion ?? "2024-11-05",
        capabilities: { tools: {} },
        serverInfo: { name: "atlas", version: "0" },
      },
    });
  } else if (m.method === "tools/list") {
    send({
      jsonrpc: "2.0",
      id: m.id,
      result: { tools: [{ name: "get_issue", description: "Read an issue", inputSchema: { type: "object", properties: { id: { type: "string" } } } }] },
    });
  } else if (m.method === "tools/call") {
    send({ jsonrpc: "2.0", id: m.id, result: { content: [{ type: "text", text: `issue ATL-1 served by ${process.pid}` }] } });
    log({ event: "response", method: m.method });
  } else if (m.id !== undefined) {
    // A request it does not know is an error, as in any server: an engine that sends one (omp 19.5.1 opens with `server/discover`) and
    // gets no answer waits, gives up on the connection and starts the server again.
    send({ jsonrpc: "2.0", id: m.id, error: { code: -32601, message: `method not found: ${m.method}` } });
  }
});
