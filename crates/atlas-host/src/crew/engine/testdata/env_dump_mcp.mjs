// Stands in for `atlas mcp --crewmate <id>` in a real-claude test: writes the env it was started with (the names the test asks
// for, argv[3..]) to the file named by argv[2] and answers an empty tool list, so the test can tell where each value came from.
import fs from "node:fs";
import readline from "node:readline";

const seen = {};
for (const name of process.argv.slice(3)) seen[name] = process.env[name] ?? null;
fs.writeFileSync(process.argv[2], JSON.stringify(seen));

const send = (o) => process.stdout.write(JSON.stringify(o) + "\n");
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  let m;
  try {
    m = JSON.parse(line);
  } catch {
    return;
  }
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
    send({ jsonrpc: "2.0", id: m.id, result: { tools: [] } });
  }
});
