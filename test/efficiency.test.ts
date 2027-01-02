import { test, expect } from "bun:test";
import { world, NETIC, OWNER } from "./harness";
import { calculate, codeMode, transform } from "../src/tools/compute";
import { compactPrompt } from "../src/agent/efficiency";
import { reuse, publicPage } from "../src/tools/reuse";
import { projectContext } from "../src/memory/project";
import { addFact, recall, forgetFact } from "../src/memory/facts";
import type { Turn } from "../src/core/turn";
import { cost } from "../src/budget";
import { changeJob, recoverJobs } from "../src/core/work";
import { catalogState } from "../src/tools/schedule";
import { runSchedule } from "../src/core/scheduler";
import { suggestions } from "../src/core/learning";
import { now } from "../src/store";
import { toolsFor } from "../src/agent/agent";

function turn(): Turn {
  return {
    user: NETIC,
    userName: "Netic",
    channel: "CGENERAL1",
    channelType: "channel",
    isDM: false,
    isOwner: false,
    ts: "100.002",
    threadTs: "100.001",
    text: "test",
    signal: AbortSignal.timeout(5000),
    progress: async () => {},
    privateSources: new Set(),
    groups: new Set(),
    uploads: [],
    files: [],
    cards: [],
  };
}

test("arithmetic bypass and bounded local reductions", async () => {
  const w = await world();
  expect((await w.say(NETIC, "<@UBREEZY00> (2 + 5) * 6?")).reply).toContain("42");
  expect(w.sent).toHaveLength(0);
  expect(calculate("2 + 3 * 4")).toBe(14);
  for (const s of ["123", "1/0", "2+3;fetch()", "1 + ()", "2+", "3 3+2"]) expect(calculate(s)).toBeNull();
  expect(
    transform({ items: [{ n: 3 }, { n: 5 }], next: 2 }, { tool: "github", args: "{}", field: "n", reduce: "average" }),
  ).toMatchObject({ sample: 2, value: 4, more: 2 });
  const r = await codeMode.run(
    {
      operations: [
        { tool: "calculate", args: "6*7" },
        { tool: "read_channel", args: '{"channel":"GSECRET01"}' },
        { tool: "github_write", args: "{}" },
      ],
    },
    { app: w.app, turn: turn() },
  );
  expect(r).toEqual([42, { error: "check read arguments or access" }, { error: "unavailable" }]);
  expect(w.calls.some((c) => c.method === "conversations.history")).toBe(false);
});
test("only prior tool transcripts leave the provider prompt", () => {
  const p = [
    { role: "user", content: "old" },
    { role: "assistant", content: [{ type: "tool-call" }] },
    { role: "tool", content: ["big"] },
    { role: "assistant", content: [{ type: "text", text: "proof" }] },
    { role: "user", content: "new" },
    { role: "tool", content: ["current"] },
  ];
  expect(compactPrompt(p)).toEqual([p[0]!, ...p.slice(3)]);
  expect(p).toHaveLength(6);
});
test("cache coalesces identical public evidence and refreshes on demand", async () => {
  const { app } = await world();
  let n = 0;
  const read = (fresh = false) =>
    reuse(
      app,
      "trial",
      "q",
      fresh,
      async () => ++n,
      () => true,
    );
  expect(await Promise.all([read(), read()])).toEqual([1, 1]);
  expect(await read()).toBe(1);
  expect(await read(true)).toBe(2);
  expect(publicPage("https://docs.github.com/en")).toBe(true);
  for (const s of [
    "https://docs.github.com/path?auth=a",
    "https://hackclub.slack.com/archives/CPRIVATE",
    "https://docs.github.com.evil.test",
  ])
    expect(publicPage(s)).toBe(false);
});
test("tool routing loads just the requested reader and logs per-turn usage", async () => {
  const w = await world([{ tool: "load_tools", args: { groups: ["read_file"] } }, { text: "done" }]);
  await w.say(NETIC, "<@UBREEZY00> hey there");
  expect(w.sent[1]!.body.tools.map((t: any) => t.name)).toContain("read_file");
  expect(w.sent[1]!.body.tools.map((t: any) => t.name)).not.toContain("get_member");
  expect(w.app.store.one("SELECT * FROM turn_usage")).toMatchObject({ calls: 2, input: 200, output: 40 });
  expect(cost("gpt-6.1-terra", { input: 1000, cached: 1000, output: 0, web: 0 })).toBe(50);
  expect(cost("gpt-6.2-sol", { input: 1000, cached: 1000, output: 0, web: 0 })).toBe(100);
  w.app.store.prune();
});
test("two failed reads can escalate without replaying writes", async () => {
  const w = await world([
    { tool: "get_member", args: { user: "nobody" } },
    { tool: "get_member", args: { user: "unknown" } },
    { text: "tag them" },
  ]);
  w.app.budget.behindPace = () => false;
  await w.say(NETIC, "<@UBREEZY00> who is somebody?");
  expect(w.sent.map((x) => x.body.model)).toEqual([w.app.config.quickModel, w.app.config.quickModel, w.app.config.model]);
});
test("links and preferences respect scope, deletion and correction visibility", async () => {
  const { app } = await world(),
    t = turn();
  const f = {
    user: t.user,
    scope: "channel" as const,
    channel: t.channel,
    thread: t.threadTs!,
    private: 0,
    subject: "Orchid",
  };
  const a = addFact(app, { ...f, body: "Orchid ships on Friday", kind: "correction", ts: t.ts })!;
  addFact(app, { ...f, body: "https://github.com/team/Orchid with <@UOWNER001>" });
  addFact(app, { ...f, channel: "GSECRET01", private: 1, kind: "preference", body: "Orchid secret replies" });
  const rows = projectContext(app, t, "Friday");
  expect(rows).toHaveLength(2);
  expect(rows[0]?.source).toContain("CGENERAL1");
  expect(JSON.stringify(await recall(app, t, "Orchid"))).not.toContain("secret");
  forgetFact(app, t, a.id);
  expect(projectContext(app, t, "Friday")).toHaveLength(0);
});
test("scoped job control, one recovery and no automatic delivery retries", async () => {
  const { app } = await world(),
    t = turn();
  app.store.run(
    "INSERT INTO jobs(id,user,channel,thread,goal,status,created,updated) VALUES('a',?,?,?,'old','running',?,?)",
    t.user,
    t.channel,
    t.threadTs,
    now(),
    now(),
  );
  const state = () => app.store.one("SELECT * FROM jobs");
  const change = (op: string, u = NETIC) => changeJob(app, u, t.channel, t.threadTs, op, "a", "use Rust");
  expect(change("pause", OWNER)).toBeNull();
  change("pause");
  expect(state().status).toBe("paused");
  change("resume");
  expect(state().status).toBe("queued");
  change("steer");
  expect(state().goal).toContain("use Rust");
  for (const next of ["queued", "interrupted"]) {
    app.store.run("UPDATE jobs SET status='running'");
    recoverJobs(app);
    expect(state().status).toBe(next);
  }
  app.store.run("UPDATE jobs SET status='delivering'");
  recoverJobs(app);
  expect(state().status).toBe("interrupted");
  expect(toolsFor(app, t, true).map((d) => d.name)).not.toContain("watch_catalog");
});
test("shop watch alerts on a changed price and ignores unchanged snapshots", async () => {
  const { app, calls } = await world();
  const seed = (hours: number) => app.store.put("shop:phantom", { checked: now(), rows: [{ name: "$50 PC grant", hours }] });
  const spec = { what: "catalog", source: "phantom", query: "grant", until: now() + 600000 };
  seed(5);
  app.store.run(
    "INSERT INTO schedules(id,user,channel,thread,kind,prompt,spec,next,created) VALUES('w',?,'DTEST','','watch','grant',?,?,?)",
    NETIC,
    JSON.stringify({ ...spec, state: await catalogState(app, spec) }),
    now(),
    now(),
  );
  const tick = () => runSchedule(app, app.store.one("SELECT * FROM schedules")!);
  await tick();
  seed(4);
  await tick();
  await tick();
  expect(calls.filter((c) => c.method === "chat.postMessage")).toHaveLength(1);
});
test("only successes rated by the asker can propose a content-free workflow", async () => {
  const { app } = await world();
  for (let i = 0; i < 3; i++)
    app.store.run(
      "INSERT INTO turns(id,user,at,tools,status) VALUES(?,?,?,?,'ok')",
      String(i),
      NETIC,
      now(),
      JSON.stringify(["search_slack", "read_thread"]),
    );
  const rate = (i: number, user: string, vote: string) =>
    app.store.run("INSERT OR REPLACE INTO ratings VALUES(?,?,?,?)", String(i), user, vote, now());
  rate(0, OWNER, "up");
  expect(suggestions(app)).toHaveLength(0);
  rate(0, NETIC, "up");
  expect(suggestions(app)[0]?.body).toContain("read_thread");
  rate(0, NETIC, "down");
  rate(1, NETIC, "down");
  expect(suggestions(app)[0]?.regression).toBe(true);
});

import { Engine } from "../src/core/engine";
import { settle } from "./harness";
test("pause resumes only the original requester's read-only work", async () => {
  const { app } = await world();
  let started = false,
    resumed = false;
  const engine = new Engine(app, async (_app, t, opts) => {
    if (opts.readOnly) {
      resumed = opts.text.includes("Orchid");
      return { text: "ready", tools: [] };
    }
    started = true;
    await new Promise<void>((_, reject) =>
      t.signal.addEventListener("abort", () => reject(t.signal.reason), { once: true }),
    );
    throw Error("unexpected completion");
  });
  let ts = 1;
  const send = (text: string) =>
    engine.onEvent({
      team_id: "T1",
      event: {
        type: "message",
        channel: "CGENERAL1",
        channel_type: "channel",
        user: NETIC,
        thread_ts: "1.1",
        ts: String(++ts) + ".1",
        text,
      },
    });
  await send("<@UBREEZY00> research Orchid");
  for (let i = 0; !started && i < 100; i++) await Bun.sleep(5);
  expect(started).toBe(true);
  await send("pause");
  await settle(engine);
  await send("resume");
  await settle(engine);
  expect(resumed).toBe(true);
  expect(
    toolsFor(app, turn(), true).some((d) => ["manage_memory", "vm_process", "workspace", "post_message"].includes(d.name)),
  ).toBe(false);
});
