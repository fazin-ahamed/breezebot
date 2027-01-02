// A scripted OpenAI Responses API for offline tests. No network, no key.
export type Step =
  | { text: string }
  | { tool: string; args: unknown }
  | { json: unknown };

export interface Sent { url: string; body: any }

export function fakeOpenAI(script: Step[] | ((sent: Sent) => Step)) {
  const sent: Sent[] = [];
  let i = 0;
  const next = (call: Sent): Step => {
    if (typeof script === "function") return script(call);
    const step = script[i++];
    if (!step) throw new Error(`fake OpenAI: unscripted call #${i} to ${call.url}`);
    return step;
  };
  const fetch = async (input: any, init?: any): Promise<Response> => {
    const url = String(input?.url ?? input);
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    const call = { url, body };
    sent.push(call);
    if (url.endsWith("/embeddings")) {
      const inputs: string[] = Array.isArray(body.input) ? body.input : [body.input];
      return Response.json({
        object: "list",
        model: body.model,
        data: inputs.map((t, index) => ({ object: "embedding", index, embedding: bagOfWords(t) })),
        usage: { prompt_tokens: 8, total_tokens: 8 },
      });
    }
    const step = next(call);
    if ("json" in step) return Response.json(step.json as any);
    const n = sent.length;
    const usage = { input_tokens: 100, output_tokens: 20, total_tokens: 120, input_tokens_details: { cached_tokens: 0 }, output_tokens_details: { reasoning_tokens: 0 } };
    const item: any = "text" in step
      ? { type: "message", id: `msg_${n}`, status: "completed", role: "assistant", content: [{ type: "output_text", text: step.text, annotations: [] }] }
      : { type: "function_call", id: `fc_${n}`, call_id: `call_${n}`, name: step.tool, arguments: JSON.stringify(step.args), status: "completed" };
    const done = { id: `resp_${n}`, object: "response", created_at: 1, model: body.model, status: "completed", output: [item], usage };
    if (!body.stream) return Response.json(done);
    const events: any[] = [{ type: "response.created", response: { ...done, status: "in_progress", output: [] } }];
    if (item.type === "message") {
      events.push({ type: "response.output_item.added", output_index: 0, item: { ...item, content: [], status: "in_progress" } });
      events.push({ type: "response.content_part.added", output_index: 0, content_index: 0, item_id: item.id, part: { type: "output_text", text: "", annotations: [] } });
      events.push({ type: "response.output_text.delta", output_index: 0, content_index: 0, item_id: item.id, delta: item.content[0].text });
    } else {
      events.push({ type: "response.output_item.added", output_index: 0, item: { ...item, arguments: "", status: "in_progress" } });
      events.push({ type: "response.function_call_arguments.delta", output_index: 0, item_id: item.id, delta: item.arguments });
    }
    events.push({ type: "response.output_item.done", output_index: 0, item });
    events.push({ type: "response.completed", response: done });
    const sse = events.map((e, seq) => `event: ${e.type}\ndata: ${JSON.stringify({ ...e, sequence_number: seq })}\n\n`).join("");
    return new Response(sse, { headers: { "content-type": "text/event-stream" } });
  };
  return { fetch: fetch as typeof globalThis.fetch, sent };
}

// Deterministic embedding: hashed bag of words, so similar sentences land close.
export function bagOfWords(text: string, dims = 64): number[] {
  const v = new Array(dims).fill(0);
  for (const word of String(text).toLowerCase().match(/[a-z0-9]+/g) ?? []) {
    let h = 2166136261;
    for (const c of word) h = Math.imul(h ^ c.charCodeAt(0), 16777619);
    v[(h >>> 0) % dims] += 1;
  }
  const norm = Math.hypot(...v) || 1;
  return v.map((x) => x / norm);
}
