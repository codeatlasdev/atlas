import { Agent } from "@mastra/core/agent";
import { createTool } from "@mastra/core/tools";
import { Mastra } from "@mastra/core";
// A mock model: no key and no network; the tool call and the interrupt are Mastra's own.
import { MockLanguageModelV3, simulateReadableStream } from "ai/test";
import { z } from "zod";
import { MastraAgent } from "@ag-ui/mastra";
import { EventEncoder } from "@ag-ui/encoder";
import { serve } from "@hono/node-server";
import { Hono } from "hono";

const port = Number(process.argv[2]);

const usage = { inputTokens: { total: 10, noCache: 10 }, outputTokens: { total: 5, text: 5 } } as any;
let step = 0;
const model = new MockLanguageModelV3({
  doStream: async () => {
    step++;
    const chunks: any[] = step % 2 === 1
      ? [
          { type: "stream-start", warnings: [] },
          { type: "tool-call", toolCallId: "call-1", toolName: "recordInvoice", input: JSON.stringify({ amount: 42 }) },
          { type: "finish", finishReason: { unified: "tool-calls", raw: "tool_calls" }, usage },
        ]
      : [
          { type: "stream-start", warnings: [] },
          { type: "text-start", id: "t1" },
          { type: "text-delta", id: "t1", delta: "Recorded the invoice." },
          { type: "text-end", id: "t1" },
          { type: "finish", finishReason: { unified: "stop", raw: "stop" }, usage },
        ];
    return { stream: simulateReadableStream({ chunks }) } as any;
  },
});

const recordInvoice = createTool({
  id: "recordInvoice",
  description: "Record an invoice; a person approves it first",
  inputSchema: z.object({ amount: z.number() }),
  requireApproval: true,
  execute: async ({ amount }: any) => ({ recorded: true, amount }),
} as any);

const agent = new Agent({ id: "invoices", name: "invoices", instructions: "record invoices", model: model as any, tools: { recordInvoice } } as any);
const mastra = new Mastra({ agents: { invoices: agent } } as any);
const ag = new MastraAgent({ agent: mastra.getAgent("invoices" as any) as any, resourceId: "r" } as any);

const app = new Hono();
app.post("/agent", async (c) => {
  const input = await c.req.json();
  const enc = new EventEncoder();
  const stream = new ReadableStream({
    start(ctl) {
      const te = new TextEncoder();
      ag.run(input).subscribe({
        next: (e: any) => ctl.enqueue(te.encode(enc.encodeSSE(e))),
        error: (e: any) => { console.error(e); ctl.close(); },
        complete: () => ctl.close(),
      });
    },
  });
  return new Response(stream, { headers: { "content-type": "text/event-stream" } });
});
serve({ fetch: app.fetch, port, hostname: "127.0.0.1" });
console.log("listening", port);
