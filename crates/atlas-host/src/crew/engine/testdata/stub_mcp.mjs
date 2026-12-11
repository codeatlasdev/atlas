// Stands in for `atlas mcp --crewmate <id>` in a real-claude test: serves `approve` (the permission-prompt tool: allows
// whatever it is asked) and `ping`, and appends one JSON line per `tools/call` to the file named by argv[2], so the
// test can tell which calls claude sent to the prompt tool and which it ran by itself.
import fs from "node:fs";
import readline from "node:readline";

const log = process.argv[2];
const send = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const tool = (name, description) => ({
  name,
  description,
  inputSchema: { type: "object", properties: {}, additionalProperties: true },
});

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
    send({
      jsonrpc: "2.0",
      id: m.id,
      result: { tools: [tool("approve", "approve a tool call"), tool("ping", "answers pong; call it when asked")] },
    });
  } else if (m.method === "tools/call") {
    const name = m.params.name;
    fs.appendFileSync(log, JSON.stringify({ tool: name, args: m.params.arguments ?? {} }) + "\n");
    const text =
      name === "approve"
        ? JSON.stringify({ behavior: "allow", updatedInput: m.params.arguments?.input ?? {} })
        : "pong";
    send({ jsonrpc: "2.0", id: m.id, result: { content: [{ type: "text", text }] } });
  } else if (m.id !== undefined) {
    send({ jsonrpc: "2.0", id: m.id, result: {} });
  }
});
