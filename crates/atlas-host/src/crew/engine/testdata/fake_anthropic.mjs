// Stands in for api.anthropic.com in a real-claude test (`ANTHROPIC_BASE_URL`, with a dummy `ANTHROPIC_API_KEY`), so
// the real `claude` binary runs without any sign-in. argv[2] is a JSON list of `{name, input}`: the tool calls the
// "model" makes, one per request, in order; after the last one it answers with text and the turn ends. claude, not
// this file, decides what happens to each call (runs it, asks the permission-prompt tool, denies it). It prints its
// port on the first line of stdout.
import http from "node:http";

const calls = JSON.parse(process.argv[2]);
const sse = (res, type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);

http
  .createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      if (req.method !== "POST" || !req.url.startsWith("/v1/messages") || req.url.includes("count_tokens")) {
        res.writeHead(200, { "content-type": "application/json" });
        return res.end(req.url.includes("count_tokens") ? '{"input_tokens":1}' : "{}");
      }
      let j = {};
      try {
        j = JSON.parse(body);
      } catch {}
      // The agent's own request carries the built-in tools; claude's side requests (titles, summaries) do not.
      const agent = (j.tools || []).some((t) => t.name === "Bash");
      const done = (j.messages || [])
        .flatMap((m) => (Array.isArray(m.content) ? m.content : []))
        .filter((b) => b.type === "tool_result").length;
      const call = agent ? calls[done] : undefined;
      res.writeHead(200, { "content-type": "text/event-stream" });
      sse(res, "message_start", {
        message: { id: "msg_fake", type: "message", role: "assistant", model: j.model || "fake", content: [], stop_reason: null, usage: { input_tokens: 1, output_tokens: 1 } },
      });
      if (call) {
        sse(res, "content_block_start", { index: 0, content_block: { type: "tool_use", id: `toolu_${done}`, name: call.name, input: {} } });
        sse(res, "content_block_delta", { index: 0, delta: { type: "input_json_delta", partial_json: JSON.stringify(call.input) } });
      } else {
        sse(res, "content_block_start", { index: 0, content_block: { type: "text", text: "" } });
        sse(res, "content_block_delta", { index: 0, delta: { type: "text_delta", text: "done" } });
      }
      sse(res, "content_block_stop", { index: 0 });
      sse(res, "message_delta", { delta: { stop_reason: call ? "tool_use" : "end_turn", stop_sequence: null }, usage: { output_tokens: 1 } });
      sse(res, "message_stop", {});
      res.end();
    });
  })
  .listen(0, "127.0.0.1", function () {
    console.log(this.address().port);
  });
