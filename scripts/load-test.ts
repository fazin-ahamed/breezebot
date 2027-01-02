// Memory under a busy, long-running workload, fully offline. Reports peak RSS
// and, under a cgroup, the cgroup's own peak.
import { readFileSync } from "node:fs";
import { createApp } from "../src/app";
import { Engine } from "../src/core/engine";
import { setConsent } from "../src/core/people";
import { handler } from "../src/slack/server";
import { fakeOpenAI } from "../test/fake-openai";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";

const TURNS = Number(process.env.TURNS ?? 60);
let n = 0;
const ai = fakeOpenAI((s) => {
  const body = JSON.stringify(s.body);
  if (body.includes("long-term memory")) return { text: `[{"body":"team ships on friday ${n}","kind":"decision","subject":"launch","replaces":[]}]` };
  if (s.body.instructions?.includes?.("Merge these")) return { text: "launch is friday" };
  if (n % 3 === 0 && !body.includes("function_call_output")) return { tool: "search_slack", args: { query: "launch date" } };
  return { text: "ight, launch is friday. ".repeat(20) };
});
const history = Array.from({ length: 100 }, (_, i) => ({ ts: `${900000 + i}.1`, user: "UNETIC002", text: "launch notes ".repeat(30) }));
const network = (async (input: any, init?: any) => {
  const url = new URL(String(input?.url ?? input));
  if (url.hostname === "slack.com") {
    const method = url.pathname.slice(5);
    const data: any = method === "auth.test" ? { user_id: "UBREEZY00", user: "breezy", team_id: "T1", url: "https://hackclub.slack.com/" }
      : method === "users.info" ? { user: { id: "U", profile: { display_name: "someone" } } }
        : method === "users.conversations" ? { channels: Array.from({ length: 10 }, (_, i) => ({ id: `C000000${i}A`, name: `c${i}` })) }
          : method === "conversations.history" || method === "conversations.replies" ? { messages: history }
            : { ts: "1.1", channel: { id: "C1", name: "x" } };
    return Response.json({ ok: true, ...data });
  }
  if (url.pathname.endsWith("/decisions")) return Response.json({ answers: [{ probability: 0.9 }], usage: { input_tokens: 10 } });
  return ai.fetch(input, init);
}) as typeof fetch;

const app = await createApp({ dataDir: mkdtempSync(`${tmpdir()}/breezy-load-`), teamId: "T1", ownerId: "UOWNER001", openaiKey: "sk-test", slackBotToken: "x", signingSecret: "s", instaboxKey: "", instaboxMachine: "", githubToken: "", agentmailKey: "", agentmailInbox: "" }, network);
const engine = new Engine(app);
const server = Bun.serve({ port: 0, fetch: handler(app, engine) });
const users = ["UOWNER001", "UNETIC002", "UJERRY003", "UPERSON04"];
for (const u of users) setConsent(app, u, true);
const rss = () => Math.round(process.memoryUsage().rss / 1048576);
const marks: any = { boot: rss() };
for (n = 0; n < TURNS; n++) {
  const user = users[n % users.length]!;
  const channel = n % 5 === 0 ? `D${user.slice(1)}` : "CGENERAL1";
  await engine.onEvent({ type: "event_callback", team_id: "T1", event_id: `E${n}`, event: { type: "message", user, text: `<@UBREEZY00> we decided to ship on friday, what's the launch status ${n}? `, channel, channel_type: channel[0] === "D" ? "im" : "channel", ts: `${1000 + n}.1`, thread_ts: n % 2 ? `${1000 + (n % 6)}.1` : undefined } });
  // Every fourth message lands while another is still running.
  if (n % 4 !== 1) while (!engine.idle()) await Bun.sleep(5);
  if (n === 0) marks.firstTurn = rss();
  if (n === Math.floor(TURNS / 2)) marks.halfway = rss();
}
while (!engine.idle()) await Bun.sleep(10);
await Bun.sleep(1500);
marks.end = rss();
Bun.gc(true);
await Bun.sleep(200);
marks.afterGc = rss();
marks.peakRss = Math.round(process.resourceUsage().maxRSS / 1024);
try {
  const cg = `/sys/fs/cgroup${readFileSync("/proc/self/cgroup", "utf8").trim().split("::")[1]}`;
  if (cg.includes("breezy-load") || cg.includes("run-")) marks.cgroupPeak = Math.round(Number(readFileSync(`${cg}/memory.peak`, "utf8")) / 1048576);
} catch {}
marks.modelCalls = ai.sent.length;
console.log(JSON.stringify(marks));
server.stop();
process.exit(0);
