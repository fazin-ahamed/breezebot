import { z } from "zod";
import { available, clip, type Def } from "./common";
import { slackTools } from "./slack";
import { githubTools } from "./github";
import { webTools } from "./web";

// Parse strict arithmetic with precedence. No JavaScript, names or shell.
export function calculate(raw: string): number | null {
  if (/^\s*\d{4}-\d\d?-\d\d?\s*$/.test(raw)) return null;
  const s = raw
    .trim()
    .replace(/^(?:calc(?:ulate)?|what(?:'s| is))\s+/i, "")
    .replace(/[=?]$/, "")
    .replaceAll("×", "*")
    .replaceAll("÷", "/");
  if (s.length > 180 || !/^[\d.()+*/\s-]+$/.test(s) || !/[\d)]\s*[-+*/]/.test(s)) return null;
  const tokens = s.match(/\d+(?:\.\d+)?|\.\d+|[^\s]/g) ?? [];
  let i = 0;
  function expr(min = 0): number {
    const first = tokens[i++];
    let n = first === "-" ? -expr(3) : first === "(" ? expr() : Number(first);
    if (first === "(" && tokens[i++] !== ")") return NaN;
    for (;;) {
      const op = tokens[i],
        prec = op === "+" || op === "-" ? 1 : op === "*" || op === "/" ? 2 : 0;
      if (prec <= min) return n;
      i++;
      const right = expr(prec);
      n = op === "+" ? n + right : op === "-" ? n - right : op === "*" ? n * right : n / right;
    }
  }
  const n = expr();
  return i === tokens.length && Number.isFinite(n) && Math.abs(n) <= Number.MAX_SAFE_INTEGER
    ? Number(n.toPrecision(15))
    : null;
}
const sources = [...slackTools, ...githubTools, ...webTools];
const operation = z.object({
  tool: z.enum(["calculate", "search_slack", "read_channel", "read_thread", "github", "hackclub_info", "fetch_url"]),
  args: z.string().max(1600).describe("expression or JSON object for that read tool"),
  filter: z.string().min(1).max(120).optional(),
  field: z.string().max(50).optional(),
  reduce: z.enum(["count", "sum", "average", "min", "max", "descending"]).optional(),
});
export function transform(result: any, op: z.infer<typeof operation>) {
  if (!op.reduce && !op.filter) return clip(result, 2000);
  const field = ["items", "messages", "results", "matches", "rows"].find((k) => Array.isArray(result?.[k]));
  let rows: any[] = field ? result[field] : Array.isArray(result) ? result : [result];
  if (result?.error) return result;
  const scope = { sample: rows.length, more: result?.next ?? result?.has_more, source: result?.source ?? result?.coverage };
  if (op.filter) rows = rows.filter((r) => JSON.stringify(r).toLowerCase().includes(op.filter!.toLowerCase()));
  if (op.reduce === "count") return { ...scope, count: rows.length };
  if (!op.reduce) return { ...scope, rows: clip(rows, 1800) };
  const key = op.field ?? "";
  const numbers = rows.map((r) => r?.[key]);
  if (!numbers.length || !numbers.every(Number.isFinite)) return { error: "choose a numeric field on all matched rows" };
  if (op.reduce === "descending")
    return {
      ...scope,
      rows: clip(
        rows.sort((a, b) => b[key] - a[key]),
        1800,
      ),
    };
  const sum = numbers.reduce((a, b) => a + b, 0);
  return {
    ...scope,
    count: numbers.length,
    value:
      op.reduce === "sum"
        ? sum
        : op.reduce === "average"
          ? sum / numbers.length
          : op.reduce === "min"
            ? Math.min(...numbers)
            : Math.max(...numbers),
  };
}
export const codeMode: Def = {
  name: "code_mode",
  group: "core",
  description:
    "Batch up to 4 read operations and calculate, filter or aggregate locally. Aggregates cover returned rows only.",
  input: z.object({ operations: z.array(operation).min(1).max(4) }),
  run: async (a, ctx) => {
    const out = [];
    for (const op of a.operations) {
      ctx.turn.signal.throwIfAborted();
      if (op.tool === "calculate") {
        out.push(calculate(op.args) ?? { error: "invalid arithmetic" });
        continue;
      }
      const def = sources.find((d) => d.name === op.tool);
      if (!def || !operation.shape.tool.safeParse(op.tool).success || !available(def, ctx.app, ctx.turn)) {
        out.push({ error: "unavailable" });
        continue;
      }
      try {
        const args = def.input.parse(JSON.parse(op.args));
        await ctx.turn.progress(def.progress?.(args) ?? def.name);
        out.push(transform(await def.run(args, ctx), op));
      } catch {
        ctx.turn.signal.throwIfAborted();
        out.push({ error: "check read arguments or access" });
      }
    }
    return out;
  },
};
