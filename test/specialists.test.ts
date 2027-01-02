import { expect, test } from "bun:test";
import { world, NETIC, OWNER } from "./harness";
import { normalize, searchShops, snapshot } from "../src/tools/shops";
import { workerTools } from "../src/tools/worker";
import { setCli } from "../src/tools/sandbox";
import { controlTools } from "../src/tools/control";
import { runJob } from "../src/core/scheduler";
import { toolsFor } from "../src/agent/agent";
import type { Turn } from "../src/core/turn";
import { setConsent } from "../src/core/people";

function turn(user = NETIC, channel = "CGENERAL1", threadTs = "100.001"): Turn {
  return {
    user,
    userName: user,
    channel,
    channelType: "channel",
    isDM: false,
    isOwner: user === OWNER,
    ts: "100.010",
    threadTs,
    text: "please research this in the background",
    signal: AbortSignal.timeout(10000),
    progress: async () => {},
    privateSources: new Set(),
    groups: new Set(),
    uploads: [],
    files: [],
    cards: [],
  };
}

test("named collections, region prices, exclusions, shell promos, and last good data", async () => {
  const { app } = await world();
  let calls = 0;
  app.fetch = (async () => {
    calls++;
    return Response.json({
      categories: [{ name: "bad" }],
      products: [
        {
          name: "$50 PC parts grant",
          available: true,
          priceHours: 10,
          prices: { in: { priceHours: 8 } },
          countries: { blocked: ["AE"] },
        },
        { name: "sold out", available: false, priceHours: 2 },
      ],
    });
  }) as unknown as typeof fetch;
  const [a, b] = await Promise.all([snapshot(app, "phantom"), snapshot(app, "phantom")]);
  expect(a).toEqual(b);
  expect(calls).toBe(1);
  const good = await searchShops(app, "phantom", "PC", "IN", 0, true);
  expect(good.items[0]).toMatchObject({ hours: 8, valuePerHour: 6.25 });
  expect((await searchShops(app, "phantom", "PC", "AE", 0, true)).total).toBe(0);
  expect(normalize("tty", { regions: [{}], prizes: [{ name: "grant", shells: 90, available: true }] }, 6)[0]?.hours).toBe(
    15,
  );
  expect(() => normalize("tty", { prizes: [] }, 0)).toThrow();
  app.store.put("shop:phantom", { ...a, checked: Date.now() - 2000000 });
  app.fetch = (async () => Response.error()) as unknown as typeof fetch;
  const stale = await snapshot(app, "phantom");
  expect(stale?.stale).toBe(true);
  expect(stale?.rows[0]?.name).toContain("PC");
  expect((await searchShops(app, "embassy")).items).toEqual([]);
});

test("fixed media worker keeps bytes out of the model and scheduled tools", async () => {
  const { app } = await world();
  app.config.instaboxKey = "fake";
  app.config.instaboxMachine = "m_fixture";
  const t = turn();
  const tool = workerTools.find((d) => d.name === "voice_media")!;
  expect(toolsFor(app, t, true).map((d) => d.name)).not.toContain(tool.name);
  expect(toolsFor(app, t, true).map((d) => d.name)).not.toContain("background_job");
  expect(await tool.run({ op: "transcribe", file: "F123" }, { app, turn: t })).toHaveProperty("error");
  const text = "hello ' quoted voice input";
  let stdin = "",
    command = "";
  setCli(async (op, args, _, input) => {
    if (op === "get")
      return {
        ok: true,
        data: { id: "m_fixture", template: { id: "agent-browser" }, spec: { vcpus: 4 }, state: "running" },
      };
    stdin = input ?? "";
    command = args.join(" ");
    return { ok: true, data: { exitCode: 0, stdout: JSON.stringify({ name: "voice.mp3", data: "YWJj" }) } };
  });
  try {
    const result = await tool.run({ op: "speak", text }, { app, turn: t });
    expect(JSON.parse(stdin).text).toBe(text);
    expect(command).not.toContain(text);
    expect(result).toEqual({ attached: "voice.mp3" });
    expect(t.uploads[0]?.data.byteLength).toBe(3);
  } finally {
    setCli(null);
  }
});

test("background work stays in its thread, streams progress, and cannot run twice", async () => {
  const { app, calls } = await world();
  const t = turn();
  const bg = controlTools.find((d) => d.name === "background_job")!;
  const { started } = (await bg.run({ op: "start", goal: "a thread specific question" }, { app, turn: t })) as any;
  const job = app.store.one<any>("SELECT * FROM jobs WHERE id=?", started);
  for (const other of [turn(OWNER), turn(NETIC, t.channel, "other"), turn(NETIC, "CCOVE0001")]) {
    expect(await bg.run({ op: "show", id: started }, { app, turn: other })).toHaveProperty("error");
  }
  let runs = 0;
  const run = async (_: any, child: Turn) => {
    runs++;
    await child.progress("verifying");
    return { text: "confirmed", steps: 1, tools: [] };
  };
  await runJob(app, job, t.signal, run);
  await runJob(app, job, t.signal, run);
  expect(runs).toBe(1);
  expect(calls.find((c) => c.method === "chat.startStream")?.params.thread_ts).toBe(t.threadTs);
  expect(JSON.stringify(calls.filter((c) => c.method === "chat.stopStream"))).toContain("confirmed");
  expect(app.store.one<any>("SELECT status FROM jobs WHERE id=?", started).status).toBe("done");
});

for (const mode of ["stop", "optout", "membership"]) {
  test("no background result after " + mode, async () => {
    const { app, engine, calls, channels } = await world();
    const t = turn(OWNER, "GSECRET01");
    const bg = controlTools.find((d) => d.name === "background_job")!;
    const { started } = (await bg.run({ op: "start", goal: "a private question" }, { app, turn: t })) as any;
    const job = app.store.one<any>("SELECT * FROM jobs WHERE id=?", started);
    await runJob(app, job, t.signal, async () => {
      if (mode === "stop") expect(engine.stop(t.channel, t.user, t.threadTs)).toBe(true);
      if (mode === "optout") setConsent(app, t.user, false);
      if (mode === "membership") channels.GSECRET01!.members = [];
      return { text: "secret result", steps: 1, tools: [] };
    });
    expect(JSON.stringify(calls)).not.toContain("secret result");
    expect(app.store.one<any>("SELECT status FROM jobs WHERE id=?", started)?.status).not.toBe("done");
  });
}

test("unjoined tracker search is public, request scoped, bot-only and rechecks visibility", async () => {
  const { app } = await world();
  const id = "C0CMSF3G66N";
  let isPrivate = false,
    changeDuringSearch = false,
    searches = 0;
  app.slack.call = (async (method: string, params: any) => {
    if (method === "conversations.info")
      return { channel: { id, is_private: isPrivate, is_member: false, name: "embassy-tracker-not-official" } };
    if (method === "users.info") return { user: { is_bot: params.user === "UBOT" } };
    if (method === "assistant.search.context") {
      searches++;
      expect(params.action_token).toBe("event");
      expect(params.channel_types).toEqual(["public_channel"]);
      if (changeDuringSearch) isPrivate = true;
      return {
        results: {
          messages: [
            { channel_id: id, author_user_id: "UBOT", content: "*NEW ITEM ADDED!* *Keyboard* Price: *80* stamps" },
            { channel_id: id, author_user_id: "UHUMAN", content: "*NEW ITEM ADDED!* *Fake* Price: *100* stamps" },
            { channel_id: "OTHER", author_user_id: "UBOT", content: "*NEW ITEM ADDED!* *Other* Price: *200* stamps" },
          ],
        },
      };
    }
    throw Error("unexpected Slack call");
  }) as any;
  const lookup = () => searchShops(app, "embassy", "", "", 0, false, "event");
  const first = await lookup();
  expect(first.total).toBe(1);
  expect(first.items[0]?.hours).toBe(8);
  expect(JSON.stringify(first.coverage)).toContain("recent public search");
  expect(app.store.get("shop:embassy")).toBeNull();
  expect((await searchShops(app, "embassy")).total).toBe(0);
  changeDuringSearch = true;
  expect((await lookup()).total).toBe(0);
  expect((await lookup()).total).toBe(0);
  expect(searches).toBe(2);
});
