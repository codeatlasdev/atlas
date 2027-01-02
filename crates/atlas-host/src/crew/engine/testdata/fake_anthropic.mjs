// Stands in for api.anthropic.com in a real-claude test (`ANTHROPIC_BASE_URL`, with a dummy `ANTHROPIC_API_KEY`), so
// the real `claude` binary runs without any sign-in. argv[2] is a JSON list of `{name, input, after_ms?, after_file?}`: the tool calls the
// "model" makes, one per request, in order; after the last one it answers with text and the turn ends. claude, not
// this file, decides what happens to each call (runs it, asks the permission-prompt tool, denies it). It prints its
// port on the first line of stdout. argv[3], when given, is a file that gets one JSON line for each request of the agent: the
// names of the tools it offered and what came back for each call so far (`results`: id, is_error, text), so a test can tell
// whether the tool of a call was there to call and what it returned, and the `model`, `thinking` and `effort` the request asked for. The agent's request is the one that offers `Bash` (claude)
// or `bash` (omp). argv[4], when it is more than 0, is a model that keeps at it: a call whose result is an error (an engine that has
// not mounted a server's tools yet answers "not found") is made again, argv[4] milliseconds later and up to 40 times, until one
// returns; then the model ends its turn. argv[5], when given, is what each request reports as used, as JSON `{input, output,
// cache_read, cache_write}` (Anthropic's `input_tokens`, `output_tokens`, `cache_read_input_tokens`,
// `cache_creation_input_tokens`): a test that reads the engine's usage back needs four numbers that differ. A call with
// `"helper": true` is made by a helper (whose first message says `HELPER:`) and by nobody else; the log's `helper` says whose
// request it was, and `said` is every text of the user's side.
// A POST to `/v1/responses` is the same script in OpenAI's Responses API (codex, opencode). A step with no `name` is the
// model's words, which end the turn: with `after_file` the test holds the last instant of a turn. A step with `status`
// fails with that HTTP status `times` times (once) before it is answered; `namespace` is a Responses tool's. `$SESSION` in an input is the last "session ID N" a call
// printed (codex's background terminals), `$TASK` and `$AGENT` the last background task and agent ids.
// A request that offers `advise` is omp's advisor: it gives the note of the first step with `advisor` once.
import fs from "node:fs";
import http from "node:http";

const all = JSON.parse(process.argv[2]);
const log = process.argv[3];
const retry = Number(process.argv[4] || 0);
const used = process.argv[5] ? JSON.parse(process.argv[5]) : null;
const sse = (res, type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);

const failed = new Map();
let advised = false;
let replies = 0;
function respond(res, call, n, words) {
  const id = `resp_${++replies}`;
  const send = (type, data) => sse(res, type, { type, ...data });
  const item = call
    ? { type: "function_call", id: `fc_${n}`, call_id: `call_${n}`, name: call.name, ...(call.namespace && { namespace: call.namespace }), arguments: JSON.stringify(call.input) }
    : { type: "message", role: "assistant", id: `msg_${replies}`, content: [{ type: "output_text", text: words, annotations: [] }] };
  send("response.created", { response: { id, created_at: 0, model: "m" } });
  send("response.output_item.added", { output_index: 0, item: call ? { ...item, arguments: "" } : { ...item, content: [] } });
  if (call) send("response.function_call_arguments.delta", { output_index: 0, item_id: item.id, delta: item.arguments });
  else send("response.output_text.delta", { output_index: 0, content_index: 0, item_id: item.id, delta: words });
  send("response.output_item.done", { output_index: 0, item });
  send("response.completed", { response: { id, usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } } });
  res.end();
}

http
  .createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", async () => {
      const responses = req.method === "POST" && req.url.startsWith("/v1/responses");
      if (!responses && (req.method !== "POST" || !req.url.startsWith("/v1/messages") || req.url.includes("count_tokens"))) {
        res.writeHead(200, { "content-type": "application/json" });
        return res.end(req.url.includes("count_tokens") ? '{"input_tokens":1}' : "{}");
      }
      let j = {};
      try {
        j = JSON.parse(body);
      } catch {}
      // The agent's own request carries the built-in tools; claude's side requests (titles, summaries) do not.
      const agent = responses ? (j.tools || []).length > 0 : (j.tools || []).some((t) => t.name === "Bash" || t.name === "bash");
      const items = Array.isArray(j.input) ? j.input : [];
      const results = responses
        ? items.filter((i) => i.type?.endsWith("_call_output")).map((i) => ({ tool_use_id: i.call_id, content: [{ text: typeof i.output === "string" ? i.output : JSON.stringify(i.output) }] }))
        : (j.messages || []).flatMap((m) => (Array.isArray(m.content) ? m.content : [])).filter((b) => b.type === "tool_result");
      const done = retry > 0 ? results.filter((r) => r.is_error !== true).length : results.length;
      const again = retry > 0 && results.length > done && results.length < 40;
      const said = (responses ? items : j.messages || [])
        .filter((m) => m.role === "user")
        .flatMap((m) => (typeof m.content === "string" ? [m.content] : m.content.filter((b) => b.type === "text" || b.type === "input_text").map((b) => b.text)));
      const helper = said.some((t) => t.includes("HELPER:"));
      const calls = all.filter((c) => !!c.helper === helper && !c.advisor);
      if (agent && log) {
        const text = (c) => (typeof c === "string" ? c : (c || []).map((x) => x.text ?? "").join(""));
        const entry = {
          offered: (j.tools || []).map((t) => t.name),
          // The whole conversation it was sent, for a test that counts how often words are in it.
          history: JSON.stringify(responses ? items : j.messages),
          helper,
          said,
          // The instructions beside the conversation (Anthropic's `system`, Responses' `instructions`).
          system: JSON.stringify(j.system ?? j.instructions ?? null),
          model: j.model ?? null,
          // What the agent asked for as reasoning: omp sends `thinking` (and `output_config.effort`), claude `output_config.effort`.
          thinking: j.thinking ?? null,
          effort: j.output_config?.effort ?? null,
          results: results.map((r) => ({ id: r.tool_use_id, is_error: r.is_error === true, text: text(r.content) })),
        };
        fs.appendFileSync(log, JSON.stringify(entry) + "\n");
      }
      // A question beside the turn (`/btw`) carries the turn's tools and calls none: its answer is words of its own.
      const beside = JSON.stringify((responses ? items.filter((i) => i.role === "user") : j.messages)?.at(-1) ?? "").includes("BESIDE:");
      let step = agent && !beside ? calls[done] : undefined;
      if (!advised && (j.tools || []).some((t) => t.name === "advise")) {
        step = all.find((c) => c.advisor);
        advised = !!step;
      }
      if (step?.status && (failed.get(step) ?? 0) < (step.times ?? 1)) {
        failed.set(step, (failed.get(step) ?? 0) + 1);
        res.writeHead(step.status, { "content-type": "application/json", "retry-after": "1" });
        return res.end(JSON.stringify({ type: "error", error: { type: "overloaded_error", message: "Overloaded" } }));
      }
      if (step?.input) {
        const printed = results.map((r) => JSON.stringify(r.content)).join("\n");
        const last = (re) => [...printed.matchAll(re)].map((m) => m[1]).at(-1);
        const input = JSON.stringify(step.input)
          .replaceAll('"$SESSION"', last(/session ID (\d+)/g) ?? "0")
          .replaceAll("$TASK", last(/ID: ([a-z0-9]+)/g) ?? "none")
          .replaceAll("$AGENT", last(/agent_id\\*":\\*"([^"\\]+)/g) ?? "none");
        step = { ...step, input: JSON.parse(input) };
      }
      // `text` is the words of a step that calls nothing.
      const call = step?.name ? step : undefined;
      const words = beside ? "answered beside" : (step?.text ?? "done");
      if (call && again) await new Promise((r) => setTimeout(r, retry));
      // A call that says when: `after_ms` makes the "model" take that long to ask for it.
      if (step?.after_ms) await new Promise((r) => setTimeout(r, step.after_ms));
      // `after_file` makes it wait for the test to write that file (30 s at most: the test then says what is missing).
      for (let i = 0; step?.after_file && !fs.existsSync(step.after_file) && i < 600; i++) await new Promise((r) => setTimeout(r, 50));
      res.writeHead(200, { "content-type": "text/event-stream" });
      if (responses) return respond(res, call, results.length, words);
      sse(res, "message_start", {
        message: { id: "msg_fake", type: "message", role: "assistant", model: j.model || "fake", content: [], stop_reason: null, usage: used ? { input_tokens: used.input, output_tokens: 1, cache_read_input_tokens: used.cache_read, cache_creation_input_tokens: used.cache_write } : { input_tokens: 1, output_tokens: 1 } },
      });
      if (call) {
        sse(res, "content_block_start", { index: 0, content_block: { type: "tool_use", id: `toolu_${results.length}`, name: call.name, input: {} } });
        sse(res, "content_block_delta", { index: 0, delta: { type: "input_json_delta", partial_json: JSON.stringify(call.input) } });
      } else {
        sse(res, "content_block_start", { index: 0, content_block: { type: "text", text: "" } });
        sse(res, "content_block_delta", { index: 0, delta: { type: "text_delta", text: words } });
      }
      sse(res, "content_block_stop", { index: 0 });
      sse(res, "message_delta", { delta: { stop_reason: call ? "tool_use" : "end_turn", stop_sequence: null }, usage: { output_tokens: used ? used.output : 1 } });
      sse(res, "message_stop", {});
      res.end();
    });
  })
  .listen(0, "127.0.0.1", function () {
    console.log(this.address().port);
  });
