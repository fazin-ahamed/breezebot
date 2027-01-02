// The monthly OpenAI budget. Amounts are estimated microdollars with a safety
// margin. Money is reserved before a call and corrected after it, so a crash or
// a lost stream can only over-count, never over-spend.
import { AsyncLocalStorage } from "node:async_hooks";
import { Store, now } from "./store";

export const LIMIT = 25_000_000;
export const BUFFER = 1_250_000;
export const IMAGE_LIMIT = 20;
export const IMAGE_BUDGET = 1_500_000;
export const FEATURE_DEFAULTS: Record<string, number> = { memory: 1_000_000, gate: 1_000_000, jobs: 5_000_000, audit: 3_000_000 };

interface Meter { cost:number; turn?:string }
export interface CallContext { user: string; feature: string; signal?: AbortSignal; meter?: Meter }
export const callContext = new AsyncLocalStorage<CallContext>();

export class BudgetError extends Error {}

const month = () => new Date().toISOString().slice(0, 7);

interface Usage { input: number; cached: number; output: number; web: number }

// µ$ per token. Input covers cache writes, so cached reads are only discounted
// where the price is certain.
function price(model: string): { input: number; output: number } {
  if (model.includes("embedding")) return { input: 0.02, output: 0 };
  if (model.startsWith("gpt-image")) return { input: 5, output: 30 };
  if (model.includes("luna")) return { input: 0.125, output: 0.5 };
  if (model.includes("terra")) return { input: 1.25, output: 5 };
  return { input: 2.5, output: 10 };
}

export function cost(model: string, u: Usage): number {
  const p = price(model);
  const standard = /^gpt-6\.(1-terra|2-sol)(-|$)/.test(model);
  const long = standard && u.input > 272000;
  const cached = standard ? Math.min(u.input,Math.max(0,u.cached)) : 0;
  // Standard rate, up to 30m writes. Reserve at the write rate until usage is known.
  return Math.ceil(((u.input-cached)*p.input + cached*(model.includes("terra") ? .05 : .10))*(long?2:1)
    + u.output*p.output*(long?1.5:1) + u.web*10_000);
}

// What a request might cost, before it is sent.
export function estimate(model: string, body: any): number {
  if (model.includes("embedding")) return cost(model, { input: JSON.stringify(body.input ?? "").length / 3, cached: 0, output: 0, web: 0 });
  if (model.startsWith("gpt-image")) return cost(model, { input: String(body.prompt ?? "").length + 256, cached: 0, output: 2000, web: 0 });
  let images = 0, documents = 0;
  const text = JSON.stringify(body, (k, v) => {
    if (typeof v === "string" && v.startsWith("data:image/")) { images++; return ""; }
    // PDFs are billed per page; size is the best guess before sending.
    if (typeof v === "string" && v.startsWith("data:application/pdf")) { documents += Math.min(40_000, Math.ceil(v.length / 60)); return ""; }
    return v;
  });
  const web = (body.tools ?? []).some((t: any) => String(t?.type).startsWith("web_search")) ? 2 : 0;
  const input = Math.ceil(text.length / 3) + images * 4_000 + documents + web * 16_000;
  const output = body.max_output_tokens ?? body.max_completion_tokens ?? (model.includes("luna") ? 300 : 3200);
  return cost(model, { input, cached: 0, output, web });
}

export function usageFrom(response: any): Usage | null {
  const u = response?.usage;
  if (!u) return null;
  const web = Array.isArray(response.output) ? response.output.filter((o: any) => o?.type === "web_search_call").length : 0;
  return {
    input: u.input_tokens ?? u.prompt_tokens ?? 0,
    cached: u.input_tokens_details?.cached_tokens ?? u.prompt_tokens_details?.cached_tokens ?? 0,
    output: u.output_tokens ?? u.completion_tokens ?? 0,
    web,
  };
}

export interface Reservation { month: string; scopes: string[]; amount: number; model: string; feature: string; user: string; at: number; done: boolean; meter?: Meter }

export class Budget {
  constructor(private store: Store) {}

  limit(scope: string): number {
    const custom = this.store.get<number>(`limit:${scope}`);
    if (custom !== null) return custom;
    if (scope === "total") return LIMIT - BUFFER;
    if (scope === "images") return IMAGE_BUDGET;
    if (scope === "images_count") return IMAGE_LIMIT;
    if (scope.startsWith("feature:")) return FEATURE_DEFAULTS[scope.slice(8)] ?? LIMIT;
    return LIMIT;
  }
  setLimit(scope: string, amount: number | null) {
    if (amount === null) this.store.del(`limit:${scope}`);
    else this.store.put(`limit:${scope}`, Math.max(0, Math.round(amount)));
  }
  spent(scope: string, m = month()): number {
    return this.store.one<{ amount: number }>("SELECT amount FROM ledger WHERE month = ? AND scope = ?", m, scope)?.amount ?? 0;
  }
  private add(m: string, scope: string, amount: number) {
    this.store.run("INSERT INTO ledger(month, scope, amount) VALUES(?, ?, ?) ON CONFLICT(month, scope) DO UPDATE SET amount = amount + excluded.amount", m, scope, amount);
  }

  reserve(model: string, feature: string, user: string, amount: number): Reservation {
    const m = month();
    const image = model.startsWith("gpt-image");
    const changes: [string, number][] = [["total", amount], [`feature:${feature}`, amount], [`user:${user}`, amount]];
    if (image) changes.push(["images", amount], ["images_count", 1]);
    this.store.tx(() => {
      for (const [scope, n] of changes) {
        if (this.spent(scope, m) + n > this.limit(scope)) {
          throw new BudgetError(image
            ? "image allowance is used up for this month (20 shared attempts)."
            : scope === "total" ? "the monthly AI budget is used up. local stuff still works."
              : `the ${scope.startsWith("feature:") ? feature : "your"} AI allowance is used up this month.`);
        }
      }
      for (const [scope, n] of changes) this.add(m, scope, n);
    });
    return { month: m, scopes: changes.map(([s]) => s).filter((s) => s !== "images_count"), amount, model, feature, user, at: now(), done: false };
  }

  settle(r: Reservation, usage: Usage | null, ok = true) {
    if (r.done) return;
    r.done = true;
    // Unknown usage keeps the full reservation.
    const actual = usage ? cost(r.model, usage) : r.amount;
    if (r.meter) r.meter.cost += actual;
    this.store.tx(() => {
      if(r.meter?.turn) this.store.run(`INSERT INTO turn_usage VALUES(?,?,?,?,?,?,?,?,?)
        ON CONFLICT(turn) DO UPDATE SET input=input+excluded.input,cached=cached+excluded.cached,output=output+excluded.output,
        savings=savings+excluded.savings,cost=cost+excluded.cost,calls=calls+1,web=web+excluded.web`,
        r.meter.turn,r.at,usage?.input??0,usage?.cached??0,usage?.output??0,usage?cost(r.model,{...usage,cached:0})-actual:0,actual,1,usage?.web??0);
      for (const scope of r.scopes) this.add(r.month, scope, actual - r.amount);
      this.store.run("INSERT INTO usage(at, model, feature, user, input, cached, output, cost, ms, ok) VALUES(?,?,?,?,?,?,?,?,?,?)",
        r.at, r.model, r.feature, r.user, usage?.input ?? 0, usage?.cached ?? 0, usage?.output ?? 0, actual, now() - r.at, ok ? 1 : 0);
    });
  }

  summary() {
    const spent = this.spent("total");
    return {
      month: month(), limit: LIMIT, spent, left: LIMIT - spent, spendable: Math.max(0, LIMIT - BUFFER - spent),
      images: this.spent("images_count"), imageLimit: IMAGE_LIMIT,
    };
  }
  // True once spending runs ahead of the calendar: then cheaper models.
  behindPace(): boolean {
    const d = new Date();
    const days = new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth() + 1, 0)).getUTCDate();
    return this.spent("total") > (LIMIT - BUFFER) * ((d.getUTCDate() + 2) / days);
  }
}

// Wraps fetch so every OpenAI request, whoever makes it (agent steps, memory
// observer, embeddings, images), goes through the ledger.
export function meteredFetch(budget: Budget, base: typeof fetch = fetch): typeof fetch {
  return (async (input: any, init?: any) => {
    const url = String(input?.url ?? input);
    const body = init?.body && typeof init.body === "string" ? JSON.parse(init.body) : {};
    // Mastra's memory processors can issue their own Responses requests.
    if (url === "https://api.openai.com/v1/responses" && body.store !== false && typeof init?.body === "string") {
      body.store = false;
      init = { ...init, body: JSON.stringify(body) };
    }
    const ctx = callContext.getStore() ?? { user: "system", feature: "memory" };
    const model = String(body.model ?? "unknown");
    ctx.signal?.throwIfAborted();
    const r = budget.reserve(model, ctx.feature, ctx.user, estimate(model, body));
    r.meter = ctx.meter;
    const signals = [init?.signal, ctx.signal].filter(Boolean) as AbortSignal[];
    let response: Response;
    try {
      response = await base(input, signals.length ? { ...init, signal: AbortSignal.any(signals) } : init);
    } catch (error) {
      budget.settle(r, null, false);
      throw error;
    }
    if (!response.ok) {
      // Rejected requests are not billed.
      budget.settle(r, response.status < 500 ? { input: 0, cached: 0, output: 0, web: 0 } : null, false);
      return response;
    }
    if (!(response.headers.get("content-type") ?? "").includes("text/event-stream") || !response.body) {
      const data = await response.clone().json().catch(() => null);
      budget.settle(r, usageFrom(data));
      return response;
    }
    const decoder = new TextDecoder();
    let tail = "";
    const scan = (text: string) => {
      tail += text;
      let at: number;
      while ((at = tail.indexOf("\n")) >= 0) {
        const line = tail.slice(0, at);
        tail = tail.slice(at + 1);
        if (!line.startsWith("data:") || !/"response\.(completed|incomplete|failed)"/.test(line)) continue;
        try { budget.settle(r, usageFrom(JSON.parse(line.slice(5)).response)); } catch { /* keep reservation */ }
      }
    };
    const through = new TransformStream<Uint8Array, Uint8Array>({
      transform(chunk, out) { scan(decoder.decode(chunk, { stream: true })); out.enqueue(chunk); },
      flush() { budget.settle(r, null); },
    });
    return new Response(response.body.pipeThrough(through), { status: response.status, headers: response.headers });
  }) as typeof fetch;
}
