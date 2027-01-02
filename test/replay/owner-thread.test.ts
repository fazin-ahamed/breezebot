import { expect, test } from "bun:test";
import { world, NETIC, JERRY, BOT, OWNER } from "../harness";
import { selfEditRequest } from "../../src/core/releases";
import { setConsent } from "../../src/core/people";
import { selfTools } from "../../src/tools/self";
import { setCli } from "../../src/tools/sandbox";
import { resolveConfirmation } from "../../src/core/confirm";

test("a deliberate tag resolves the requester's earlier mention in a private thread, without a model call", async () => {
  const w = await world([{ text: "ok" }]);
  const channel = "GSECRET01";
  w.channels[channel]!.members.push(NETIC);
  const first = await w.say(OWNER, `<@${BOT}> remember <@${NETIC}> for this thread`, { channel });
  const opts = { channel, thread: first.ts };
  const count = w.sent.length;
  const reply = await w.say(OWNER, "btw can u tag Netic?", opts);
  expect(reply.posts).toEqual([expect.objectContaining({ channel, thread: first.ts, text: `<@${NETIC}>` })]);
  expect(reply.calls.find((c) => c.method === "chat.postMessage")!.params.blocks).toBeUndefined();
  expect(w.sent.length).toBe(count);
  expect((await w.say(OWNER, "ping Netic", opts)).reply).toContain("already tagged");
});

test("model output and other people's tags cannot authorize a notification", async () => {
  const w = await world(() => ({ text: `<@${NETIC}> <!channel>` }));
  const first = await w.say(OWNER, `<@${BOT}> who is <@${NETIC}>?`);
  expect(first.reply).not.toContain("<@");
  const second = await w.say(JERRY, `<@${BOT}> tag Netic`, { thread: first.ts });
  expect(second.reply).toContain("which person");
  for (const text of ["don't tag Netic", "> tag Netic", "tag everyone", "tag Netic and Jerry"]) {
    const r = await w.say(OWNER, `<@${BOT}> ${text}`, { thread: first.ts });
    expect(r.reply).not.toMatch(/<@|<!/);
  }
  setConsent(w.app, NETIC, false);
  expect((await w.say(OWNER, `<@${BOT}> tag <@${NETIC}>`)).reply).not.toContain("<@");
  expect((await w.say(OWNER, `<@${BOT}> ping <@${JERRY}>`, { channel: "GSECRET01" })).reply).not.toContain("<@");
});

test("self-edit intent requires the owner's action and the right subject", () => {
  const initial = "nah i meant like make an edit to ur self like the code";
  expect(selfEditRequest(initial)).toBe(true);
  expect(selfEditRequest("make the eddit and push the changes", [initial])).toBe(true);
  for (const text of ["u done?", "don't change your code", "how can i edit your code?", "can u edit ur own source code?"])
    expect(selfEditRequest(text, [initial])).toBe(false);
  expect(selfEditRequest("make the eddit and push the changes")).toBe(false);
});

test("a signed owner thread follow-up reads source, tests once, and previews the exact PR privately", async () => {
  const path = "src/slack/text.ts";
  const w = await world([
    { tool: "read_my_source", args: { path } },
    {
      tool: "fix_my_code",
      args: { title: "adjust display", why: "readability", edits: [{ path, find: "before", replace: "after" }] },
    },
    { text: "pushed to main" },
  ]);
  const channel = "GSECRET01",
    thread = "999999.000100";
  w.channels[channel]!.messages.push({ user: OWNER, text: "make an edit to ur self like the code", ts: thread });
  const read = selfTools.find((t) => t.name === "read_my_source")!;
  const actual = read.run;
  const writes: string[] = [];
  const originalFetch = w.app.fetch;
  w.app.config.githubToken = "fixture";
  w.app.config.instaboxKey = "fixture";
  w.app.config.instaboxMachine = "m_fixture";
  w.app.fetch = (async (url: string, opts: any) => {
    if (!String(url).startsWith("https://api.github.com")) return originalFetch(url, opts);
    if (opts.method !== "GET") writes.push(url);
    if (url.endsWith("/main")) return Response.json({ object: { sha: "a".repeat(40) } });
    if (url.includes("/contents/")) return Response.json({ content: Buffer.from("before").toString("base64") });
    if (url.endsWith("/git/trees")) return Response.json({ sha: "b".repeat(40) });
    if (url.endsWith("/git/commits")) return Response.json({ sha: "c".repeat(40) });
    if (url.endsWith("/pulls")) return Response.json({ html_url: "https://example.org/fixture", number: 3 });
    return Response.json({ default_branch: "main", tree: { sha: "d".repeat(40) } });
  }) as any;
  setCli(async (op) => ({
    ok: true,
    data:
      op === "get"
        ? { id: "m_fixture", state: "running", template: { id: "agent-browser" }, spec: { vcpus: 4 } }
        : { exitCode: 0, stdout: "BREEZY_TREE=" + "b".repeat(40) },
  }));
  read.run = async (a, { turn }) => {
    turn.selfEdit!.read.add(a.path);
    return { source: "before" };
  };
  try {
    const result = await w.say(OWNER, `<@${BOT}> make the eddit and push the changes`, { channel, thread });
    const calls = w.sent.filter((s) => s.url.endsWith("/responses"));
    expect(calls[0]!.body.tools.map((t: any) => t.name)).toEqual(["read_my_source"]);
    expect(calls[1]!.body.tools.map((t: any) => t.name)).toEqual(["read_my_source", "fix_my_code"]);
    expect(result.reply).not.toContain("pushed to main");
    const card = result.calls.find((c) => c.method === "chat.postEphemeral")!;
    expect(card.params.user).toBe(OWNER);
    expect(card.params.blocks[0].text.text).toContain("- before\n+ after");
    expect(result.posts.filter((p) => p.method !== "chat.postEphemeral").some((p) => p.text.includes("before"))).toBe(false);
    const id = card.params.blocks[1].elements[0].value;
    await resolveConfirmation(w.app, id, NETIC, true);
    expect(writes).toHaveLength(0);
    expect(await resolveConfirmation(w.app, id, OWNER, true)).toContain("example.org/fixture");
    expect(writes).toHaveLength(4);
  } finally {
    read.run = actual;
    setCli(null);
  }
});

test("other speakers cannot turn an owner follow-up into an edit or invoke self tools", async () => {
  const w = await world();
  const channel = "CGENERAL1",
    thread = "999999.000100";
  w.channels[channel]!.messages.push({ user: NETIC, text: "edit your own source code", ts: thread });
  await w.say(OWNER, "<@" + BOT + "> make the eddit and push the changes", { channel, thread });
  await w.say(NETIC, "<@" + BOT + "> make an edit to ur self like the code", { channel, thread });
  for (const call of w.sent.filter((s) => s.url.endsWith("/responses"))) {
    const names = call.body.tools.map((t: any) => t.name);
    expect(names).not.toContain("read_my_source");
    expect(names).not.toContain("fix_my_code");
  }
});
