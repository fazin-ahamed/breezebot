// Measures what the Mastra pieces cost in resident memory. Offline.
import { createOpenAI } from "@ai-sdk/openai";
import { fakeOpenAI } from "../test/fake-openai";

const rss = () => Math.round(process.memoryUsage().rss / 1048576);
async function main() {
  const marks: Record<string, number> = { start: rss() };
  const { Agent } = await import("@mastra/core/agent");
  const { createTool } = await import("@mastra/core/tools");
  const { z } = await import("zod");
  marks.core = rss();
  const { Memory } = await import("@mastra/memory");
  const { LibSQLStore } = await import("@mastra/libsql");
  marks.memory = rss();

  const fake = fakeOpenAI((c) => JSON.stringify(c.body).includes("function_call_output") ? { text: "done" } : { tool: "echo", args: { q: "x" } });
  const openai = createOpenAI({ apiKey: "test", fetch: fake.fetch });
  const { InMemoryStore } = await import("@mastra/core/storage");
  const { MastraCompositeStore } = await import("@mastra/core/storage");
  const { MemoryLibSQL } = await import("@mastra/libsql");
  const { createClient } = await import("@libsql/client");
  const only = () => new MastraCompositeStore({ id: "m", domains: { memory: new MemoryLibSQL({ client: createClient({ url: `file:/tmp/breezy-probe/m-${process.pid}.db` }) }) } });
  const store = process.env.STORE === "only" ? only() : process.env.STORE === "mem" ? new InMemoryStore() : new LibSQLStore({ id: "probe", url: `file:/tmp/breezy-probe/p-${process.pid}.db` });
  const memory = new Memory({
    storage: store,
    options: { lastMessages: 20, observationalMemory: process.env.NOOM ? false : { model: openai("gpt-6-luna"), scope: "thread" } },
  });
  const agent = new Agent({
    id: "probe", name: "probe", instructions: "short", model: openai("gpt-6-luna"), ...(process.env.NOMEM ? {} : { memory }),
    tools: { echo: createTool({ id: "echo", description: "echo", inputSchema: z.object({ q: z.string() }), execute: async ({ q }) => ({ q }) }) },
  });
  for (let i = 0; i < Number(process.env.TURNS ?? 5); i++) {
    const out = await agent.generate(`hello ${i} ${"word ".repeat(200)}`, process.env.NOMEM ? {} : { memory: { thread: "t", resource: "r" } });
    if (i === 0) marks.firstTurn = rss();
    if (!out.text.includes("done")) throw new Error("bad output " + JSON.stringify(out.text) + " " + String(out.error?.message));
  }
  marks.manyTurns = rss();
  (globalThis as any).Bun?.gc(true);
  (globalThis as any).gc?.();
  await new Promise((r) => setTimeout(r, 200));
  marks.afterGc = rss();
  marks.peak = Math.round(process.resourceUsage().maxRSS / 1024);
  console.log(JSON.stringify({ runtime: process.versions.bun ? "bun" : "node", ...marks, calls: fake.sent.length }));
  process.exit(0);
}
main();
