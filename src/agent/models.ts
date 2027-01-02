// OpenAI access. Every call goes through the budget's metered fetch.
import { createOpenAI, type OpenAIProvider } from "@ai-sdk/openai";
import { callContext } from "../budget";
import type { App } from "../core/turn";

let provider: OpenAIProvider | null = null;
export function openai(app: App): OpenAIProvider {
  provider ??= createOpenAI({ apiKey: app.config.openaiKey || "missing", fetch: app.fetch });
  return provider;
}
export function resetModels() { provider = null; }

async function post(app: App, path: string, body: unknown, ms: number): Promise<any> {
  const res = await app.fetch(`https://api.openai.com/v1/${path}`, {
    method: "POST",
    headers: { authorization: `Bearer ${app.config.openaiKey}`, "content-type": "application/json" },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(ms),
  });
  if (!res.ok) throw new Error(`OpenAI ${path}: ${res.status}`);
  return res.json();
}

// Plain completion for small internal jobs (memory, consolidation).
export async function complete(app: App, opts: { model: string; instructions: string; input: string | unknown[]; maxTokens: number; feature: string; user: string }): Promise<string> {
  const data = await callContext.run({ user: opts.user, feature: opts.feature }, () => post(app, "responses", {
    model: opts.model, instructions: opts.instructions, input: opts.input, max_output_tokens: opts.maxTokens, store: false,
  }, 45_000));
  return (data.output ?? []).flatMap((o: any) => o.content ?? []).filter((c: any) => c.type === "output_text").map((c: any) => c.text).join("");
}

// A yes/no probability from the cheap Decisions endpoint.
export async function decide(app: App, user: string, evidence: string, question: string): Promise<number> {
  const data = await callContext.run({ user, feature: "gate" }, () => post(app, "decisions", {
    model: app.config.decisionModel, input: evidence, questions: [{ type: "predicate", name: "q", instructions: question }],
  }, 4_000));
  const p = data.answers?.[0]?.probability;
  if (typeof p !== "number") throw new Error("no probability");
  return p;
}

export async function embed(app: App, user: string, texts: string[]): Promise<Float32Array[]> {
  if (!texts.length) return [];
  const data = await callContext.run({ user, feature: "memory" }, () =>
    post(app, "embeddings", { model: app.config.embeddingModel, input: texts, dimensions: 256 }, 8_000));
  return data.data.sort((a: any, b: any) => a.index - b.index).map((d: any) => Float32Array.from(d.embedding));
}

export function cosine(a: Float32Array, b: Float32Array): number {
  let dot = 0, x = 0, y = 0;
  for (let i = 0; i < Math.min(a.length, b.length); i++) { dot += a[i]! * b[i]!; x += a[i]! * a[i]!; y += b[i]! * b[i]!; }
  return dot / (Math.sqrt(x * y) || 1);
}
