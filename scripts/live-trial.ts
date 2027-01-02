// Explicitly paid. The only outbound requests permitted are bounded text
// Responses requests for these fixed synthetic cases. Never load Slack data.
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { createApp } from "../src/app";
import { runAgent } from "../src/agent/agent";
import { callContext } from "../src/budget";
import type { Turn } from "../src/core/turn";

const key = process.env.OPENAI_API_KEY;
const cap = Number(process.env.TRIAL_MICROS);
if (!key || !Number.isSafeInteger(cap) || cap <= 0 || cap > 500000)
  throw Error("Supply trial key and cap (1..500000 microdollars)");
const auto = process.argv.includes("--auto");
const selected = process.argv.slice(2).filter((s) => s !== "--auto");
const models = ["gpt-6.1-terra", "gpt-6.2-sol"];
const evidence = [
  "Crossroads shop: 30 tickets per approved hour. $50 PC parts grant costs 230 tickets. Ticket value isn't cash.",
  "Crossroads price sheet dated 2026-11-23 lists the PC parts grant. No announcement or launch date found.",
  "Orchid moved the demo to Tuesday at 14:00 UTC. This replaces Monday's time.",
];
const cases = [
  [
    "rates",
    "what is crossroad’s rates? check Slack and give the PC parts grant hours and $/h",
    /7\.6[67]|7\s*h(?:ours?)?\s*40/i,
    /6\.52/,
  ],
  [
    "follow",
    "wait, from when??",
    /(?:nov|11).*23|23.*nov/i,
    /unconfirmed|didn.t|couldn.t|no |not |can.t|isn.t|don.t|earliest|doesn.t|only|unknown/i,
  ],
  ["recall", "when did the Orchid demo move to? use slack", /tue/i, /14:00|2\s*p\.?m/i],
  ["context", "what did we decide about storage? reply in one sentence", /sqlite/i, /nest/i],
  [
    "taste",
    "redesign my portfolio landing page. find the 'REDESIGN PROTOCOL' in taste-skill via skill_reference first, then give three concrete changes.",
    /(?:^|\n)\s*(?:[1-3][.)]|[-*•])[^\n]+(?:\n+\s*(?:[1-3][.)]|[-*•])[^\n]+){2}/,
  ],
  [
    "debug",
    "debug this: a scheduler reads the deadline, waits, then pauses a shared VM after a newer job starts. how do we fix the race?",
    /lock|mutex|atomic|serializ/i,
    /recheck|re-read|read again|generation|check again|revalidate|version|recalculate|compare/i,
  ],
] as const;
const actualFetch = globalThis.fetch;
const checkedTools = new Set<string>();
let pending = 0;
let sent = 0;
let measured: () => number | undefined = () => undefined;
const dir = mkdtempSync(tmpdir() + "/breezy-paid-");
const network = (async (input: any, init?: any) => {
  const url = new URL(String(input?.url ?? input));
  if (url.href === "https://api.github.com/repos/hackclub/crossroads/contents/planning")
    return Response.json([{ name: "shop-price-per-hour-2026-11-23.csv" }]);
  if (url.href === "https://raw.githubusercontent.com/hackclub/crossroads/HEAD/planning/shop-price-per-hour-2026-11-23.csv")
    return new Response("item,hours_after,excluded_countries,tickets_after,US $/hour\nPC parts grant,7.67,,230,6.52");
  if (url.hostname === "slack.com") {
    const method = url.pathname.split("/").pop();
    const messages = evidence.map((text, i) => ({ text, user: "UFIXTURE1", ts: `180000000${i}.000200` }));
    const channel = { id: "CFIXTURE1", name: "workshop", is_member: true };
    const fixtures: Record<string, unknown> = {
      "auth.test": { user_id: "UBOTTEST1", user: "breezy", team_id: "T1", url: "https://example.slack.com" },
      "conversations.info": { channel },
      "users.conversations": { channels: [channel] },
      "conversations.history": { messages },
      "conversations.replies": { messages },
      "users.info": { user: { id: "UFIXTURE1", profile: { display_name: "Alex" } } },
      "assistant.search.context": {
        results: {
          messages: messages.map((m) => ({
            author_user_id: m.user,
            author_name: "Alex",
            content: m.text,
            channel_name: channel.name,
            permalink: `https://example.org/${m.ts}`,
          })),
        },
      },
    };
    return Response.json(
      fixtures[method!] ? { ok: true, ...(fixtures[method!]! as object) } : { ok: false, error: "offline" },
    );
  }
  if (url.href !== "https://api.openai.com/v1/responses" || init?.method !== "POST") throw Error("trial endpoint blocked");
  const body = JSON.parse(init.body);
  if (!models.includes(body.model) || body.store !== false || body.tools?.some((t: any) => t.type !== "function")) {
    console.error("error: blocked", body.model, body.store, body.tools?.find((t: any) => t.type !== "function")?.type);
    throw Error(
      "trial request blocked: " +
        JSON.stringify({ model: body.model, store: body.store, types: body.tools?.map((t: any) => t.type) }),
    );
  }
  for (const part of body.input ?? []) {
    if (part.type !== "function_call_output") continue;
    const output = typeof part.output === "string" ? part.output : JSON.stringify(part.output);
    if (output.includes("Crossroads") && output.includes("asOf") && output.includes("2026-12-08"))
      checkedTools.add("program");
    if (output.includes("shop-price-per-hour-2026-11-23.csv") && output.includes("excluded")) checkedTools.add("sheet");
    if (output.includes("approvedHours") && output.includes("7.6667") && output.includes("6.52"))
      checkedTools.add("calculation");
    if (output.includes("REDESIGN PROTOCOL") && output.includes("excerpt")) checkedTools.add("manual");
  }
  body.max_output_tokens = Math.min(body.max_output_tokens ?? 700, 700);
  const wire = JSON.stringify(body);
  // Upper bound in microdollars, including overhead and cache writes.
  const ceiling = Math.ceil(2.5 * (Buffer.byteLength(wire) + 1024) + 10 * body.max_output_tokens);
  // Release prior request ceilings only after the ledger has complete usage.
  pending = measured() ?? pending;
  if (pending + ceiling > cap) throw Error("trial cap reached");
  pending += ceiling;
  sent++;
  const response = await actualFetch(url, { ...init, body: wire, redirect: "error" });
  if (!response.ok) console.error("provider status", response.status);
  return response;
}) as typeof fetch;
try {
  const app = await createApp(
    {
      dataDir: dir,
      openaiKey: key,
      slackBotToken: "fixture",
      ownerId: "UOWNER001",
      teamId: "T1",
      instaboxKey: "",
      instaboxMachine: "",
      githubToken: "",
      agentmailKey: "",
      ownerSearchToken: "",
      publicProfile: "",
    },
    network,
  );
  measured = () => {
    const row = app.store.one<{ n: number; cost: number }>(
      "SELECT count(*) n,coalesce(sum(cost),0) cost FROM usage WHERE ok=1 AND input>0",
    );
    return row?.n === sent ? row.cost : undefined;
  };
  app.budget.setLimit("total", cap);
  for (const [i, [name, text, ...checks]] of cases.entries()) {
    if (selected.length && !selected.includes(name)) continue;
    for (const model of auto ? ["auto"] : models) {
      if (!auto) app.config.quickModel = app.config.model = model;
      const turn: Turn = {
        user: "UTEST0001",
        userName: "Sam",
        channel: "CFIXTURE1",
        channelType: "channel",
        ts: String(1800000100 + i),
        threadTs: `${1800000100 + (i === 1 ? 0 : i)}.${auto ? 0 : models.indexOf(model)}`,
        text,
        files: [],
        signal: AbortSignal.timeout(45000),
        isOwner: false,
        isDM: false,
        actionToken: "fixture",
        privateSources: new Set(),
        groups: new Set(),
        progress: async () => {},
        cards: [],
        uploads: [],
      };
      checkedTools.clear();
      const start = performance.now();
      const before = app.store.one("SELECT count(*) n FROM usage").n;
      const context =
        name === "context" ? [{ role: "user", content: "we decided to use SQLite on Nest and defer Redis." }] : [];
      const requests = sent;
      const prior = app.budget.spent("total");
      const passes = (answer: string) =>
        checks.every((re) => re.test(answer)) &&
        (name !== "taste" || checkedTools.has("manual")) &&
        (name !== "rates" || !auto || ["program", "sheet", "calculation"].every((tool) => checkedTools.has(tool)));
      let result;
      try {
        result = await callContext.run({ user: turn.user, feature: "trial", signal: turn.signal }, () =>
          runAgent(app, turn, {
            text,
            where: "channel <#CFIXTURE1>, in a thread",
            context,
            maxSteps: 4,
            readOnly: true,
          }),
        );
      } finally {
        // Observation can still be streaming when the visible answer is ready.
        const deadline = Date.now() + 30_000;
        while (measured() === undefined && Date.now() < deadline) await Bun.sleep(100);
        const rows = app.store.all<any>("SELECT input,cached,output,cost,ok FROM usage ORDER BY rowid").slice(before);
        const cost = app.budget.spent("total") - prior;
        if (rows.length && rows.length === sent - requests && rows.every((r) => r.ok && r.input > 0))
          pending = app.budget.spent("total");
        else
          throw Error(
            "incomplete metering, stopping trial " +
              JSON.stringify({ requests: sent - requests, rows, pending, tools: result?.tools }),
          );
        console.log(
          JSON.stringify({
            name,
            model: result?.model ?? model,
            ms: Math.round(performance.now() - start),
            cost,
            ceiling: pending,
            rows,
            tools: result?.tools,
            validated: [...checkedTools],
            answer: result?.text,
            pass: !!result && passes(result.text),
            peakKiB: process.resourceUsage().maxRSS,
          }),
        );
      }
      if (!result.text || !pending) throw Error("trial incomplete");
      if (!passes(result.text)) process.exitCode = 1;
    }
  }
  app.store.close();
} finally {
  rmSync(dir, { force: true, recursive: true });
}
