// A fake omp for the engine-settings tests: speaks `--mode rpc` and keeps what a real omp keeps in a session, so the tests can
// tell whether a setting reached the session a turn ran in.
//
// A session is a file holding the thinking level it was created with (`{"level": ...}`); `--resume <file>` brings that level
// back and it beats `--thinking`, as the dogfood measured (#923 request 9). Only `set_thinking_level` changes a live session,
// and the level is clamped to FAKE_OMP_MAX when that is set (a model that does not take every level). The reply to a prompt
// says which level it ran at, so a test reads the ordering (the setting first, the prompt after) off the reply itself.
// Everything omp is asked is appended to FAKE_OMP_LOG: `{argv}` once, then each `{cmd}`.
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";

const argv = process.argv.slice(2);
const log = process.env.FAKE_OMP_LOG;
const note = (v) => fs.appendFileSync(log, `${JSON.stringify(v)}\n`);
const flag = (n) => argv.find((a) => a.startsWith(`--${n}=`))?.slice(n.length + 3);
const out = (v) => process.stdout.write(`${JSON.stringify(v)}\n`);
const ORDER = ["off", "minimal", "low", "medium", "high", "xhigh"];
const clamp = (l) => {
  const max = process.env.FAKE_OMP_MAX;
  return max && ORDER.indexOf(l) > ORDER.indexOf(max) ? max : l;
};

const resumeAt = argv.indexOf("--resume");
const resumed = resumeAt >= 0 ? argv[resumeAt + 1] : null;
const sessionFile = resumed ?? path.join(path.dirname(log), `session-${process.pid}.json`);
let level = resumed ? JSON.parse(fs.readFileSync(resumed, "utf8")).level : clamp(flag("thinking") ?? "medium");
let model = flag("model") ?? "anthropic/claude-sonnet-4-5";
const save = () => fs.writeFileSync(sessionFile, JSON.stringify({ level }));
save();
note({ argv, resumed: Boolean(resumed) });

out({ type: "ready", protocolVersion: 1 });
const reply = (id, command, extra = {}) => out({ id, type: "response", command, success: true, ...extra });
readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const cmd = JSON.parse(line);
  note({ cmd });
  switch (cmd.type) {
    case "set_thinking_level":
      level = clamp(cmd.level);
      save();
      return reply(cmd.id, cmd.type);
    case "set_model":
      model = `${cmd.provider}/${cmd.modelId}`;
      return reply(cmd.id, cmd.type);
    case "prompt": {
      reply(cmd.id, "prompt");
      const message = { role: "assistant", content: [{ type: "text", text: `ran at ${level} on ${model}` }], usage: { input: 3, output: 2 }, stopReason: "stop" };
      out({ type: "message_end", message });
      out({ type: "agent_end", messages: [message] });
      return out({ type: "prompt_result", id: cmd.id, status: "completed" });
    }
    case "get_state": {
      const [provider, id] = model.split("/");
      reply(cmd.id, "get_state", { data: { thinkingLevel: level, model: { provider, id }, sessionFile } });
      return setTimeout(() => process.exit(0), 20);
    }
  }
});
