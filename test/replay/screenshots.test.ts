// The failures in Fazin's screenshots, replayed offline.
import { describe, expect, test } from "bun:test";
import { JERRY, NETIC, OWNER, world } from "../harness";

const modelCalls = (w: Awaited<ReturnType<typeof world>>) => w.sent.filter((s) => s.url.endsWith("/responses")).length;

describe("screenshot cases", () => {
  test("budget question: answered from the ledger, privately, with no model call", async () => {
    const w = await world();
    const r = await w.say(OWNER, "breezy how much budget left?");
    expect(r.posts).toHaveLength(1);
    expect(r.posts[0]!.method).toBe("chat.postEphemeral");
    expect(r.reply).toMatch(/\$25\.00 left of \$25\.00.*spendable/);
    expect(modelCalls(w)).toBe(0);
    const other = await w.say(NETIC, "<@UBREEZY00> how much budget left?");
    expect(other.reply).toBe("i've got a shared $25.00 monthly AI cap.");
  });

  test("'breh one min', side talk, then a follow-up without a mention", async () => {
    const w = await world((s) => ({ text: "sure" }));
    const first = await w.say(OWNER, "<@UBREEZY00> help me name a hackathon");
    expect(first.reply).toContain("sure");
    const calls = modelCalls(w);
    const pause = await w.say(OWNER, "breh one min", { thread: first.ts });
    expect(pause.posts).toHaveLength(0);
    const side = await w.say(NETIC, "<@UJERRY003> can u nuke the breeze", { thread: first.ts });
    expect(side.posts).toHaveLength(0);
    expect(modelCalls(w)).toBe(calls);
    const follow = await w.say(OWNER, "ok so make it shorter", { thread: first.ts });
    expect(follow.reply).toContain("sure");
  });

  test("tagging someone first then asking for a DM previews privately; 'send it' never sends", async () => {
    const w = await world([
      { tool: "load_tools", args: { groups: ["messaging"] } },
      { tool: "dm_for_me", args: { user: `<@${NETIC}>`, text: "imma slime u" } },
      { text: "preview's up, hit Send DM if that's right" },
      { text: "hit the button to send it" },
    ]);
    const first = await w.say(OWNER, `<@${NETIC}> send a dm to this dude saying imma slime u <@UBREEZY00>`);
    const card = first.calls.find((c) => c.method === "chat.postEphemeral" && JSON.stringify(c.params).includes("breezy_confirm"));
    expect(card?.params.user).toBe(OWNER);
    expect(JSON.stringify(card!.params)).toContain("imma slime u");
    expect(first.calls.some((c) => c.method === "conversations.open")).toBe(false);
    const typed = await w.say(OWNER, "<@UBREEZY00> send it", { thread: first.ts });
    expect(typed.calls.some((c) => c.method === "conversations.open")).toBe(false);

    const id = JSON.parse(JSON.stringify(card!.params.blocks))[1].elements[0].value;
    const press = (user: string) => w.http(w.signed(new URLSearchParams({ payload: JSON.stringify({ type: "block_actions", team: { id: "T1" }, user: { id: user }, actions: [{ action_id: "breezy_confirm", value: id }] }) }).toString(), "application/x-www-form-urlencoded"));
    await press(NETIC);
    await Bun.sleep(50);
    expect(w.calls.some((c) => c.method === "conversations.open")).toBe(false);
    await press(OWNER);
    await press(OWNER);
    await Bun.sleep(100);
    const sends = w.calls.filter((c) => c.method === "chat.postMessage" && String(c.params.text).includes("via Breezy"));
    expect(sends).toHaveLength(1);
    expect(sends[0]!.params.text).toContain("imma slime u");
  });

  test("'can u edit ur own source code' reaches the model with the self tools", async () => {
    const w = await world([{ text: "yea, DM me what u want changed. i can't deploy myself." }]);
    const r = await w.say(OWNER, "hmmm can u edit ur own source code?", { channel: "D00OWNER" });
    expect(r.reply).toContain("yea");
    const body = JSON.stringify(w.sent[0]!.body);
    expect(body).toContain("fix_my_code");
    expect(body).toContain("self: my own code");
  });

  test("the public channel never gets owner-only tools", async () => {
    const w = await world([{ text: "nah not from here" }]);
    await w.say(NETIC, "<@UBREEZY00> can u edit ur own source code?");
    const tools = w.sent[0]!.body.tools.map((t: any) => t.name);
    expect(tools).not.toContain("fix_my_code");
    expect(tools).not.toContain("run_command");
    expect(tools).not.toContain("private_search");
  });

  test("a private channel stays closed to people who aren't in it", async () => {
    const w = await world([
      { tool: "read_channel", args: { channel: "<#GSECRET01>" } },
      { text: "that one's private" },
    ]);
    w.channels.GSECRET01!.messages.push({ ts: "5.1", user: OWNER, text: "launch code is PURPLE" });
    await w.say(NETIC, "what's new in <#GSECRET01>?", { channel: "DNETIC002" });
    const second = JSON.stringify(w.sent[1]!.body.input);
    expect(second).toContain("private and you're not in it");
    expect(second).not.toContain("PURPLE");
  });

  test("a member can read their private channel from a DM", async () => {
    const w = await world([
      { tool: "read_channel", args: { channel: "<#GSECRET01>" } },
      { text: "launch code's in there" },
    ]);
    w.channels.GSECRET01!.messages.push({ ts: "5.1", user: OWNER, text: "launch code is PURPLE" });
    await w.say(OWNER, "what's new in <#GSECRET01>?", { channel: "D00OWNER" });
    expect(JSON.stringify(w.sent[1]!.body.input)).toContain("PURPLE");
  });

  test("a repo link given after the ask reaches the model with the thread history", async () => {
    const w = await world([{ text: "on it" }, { text: "reading it" }]);
    const first = await w.say(OWNER, "<@UBREEZY00> audit loadout for me");
    await w.say(OWNER, "<https://github.com/jeremy341/loadout>\nhere u go\nbreezy did u start?", { thread: first.ts });
    expect(JSON.stringify(w.sent[1]!.body.input)).toContain("github.com/jeremy341/loadout");
  });

  test("messages people sent between turns are in the next turn", async () => {
    const w = await world([{ text: "ok" }, { text: "jerry said friday" }]);
    const first = await w.say(OWNER, "<@UBREEZY00> when's launch?");
    w.channels.CGENERAL1!.messages.push({ ts: "1000001.500000", thread_ts: first.ts, user: JERRY, text: "launch moved to friday" });
    await w.say(OWNER, "<@UBREEZY00> and now?", { thread: first.ts });
    expect(JSON.stringify(w.sent[1]!.body.input)).toContain("Jerry");
    expect(JSON.stringify(w.sent[1]!.body.input)).toContain("launch moved to friday");
  });

  test("'stop' stops the requester's running turn", async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const w = await world();
    (w.engine as any).run = async (_: any, turn: any) => {
      await new Promise((resolve, reject) => { turn.signal.addEventListener("abort", () => reject(turn.signal.reason)); gate.then(resolve); });
      return { text: "finished anyway", tools: [] };
    };
    const pending = w.say(OWNER, "<@UBREEZY00> write a long thing");
    await Bun.sleep(30);
    await w.engine.onEvent({ type: "event_callback", team_id: "T1", event_id: "EvStop", event: { type: "message", user: OWNER, text: "stop", channel: "CGENERAL1", channel_type: "channel", ts: "2000000.1", thread_ts: (w.channels.CGENERAL1!.messages[0] as any).ts } });
    release();
    const r = await pending;
    expect(r.reply).not.toContain("finished anyway");
  });

  test("first contact asks consent once and answers the original message after a yes", async () => {
    const w = await world([{ text: "heyy" }]);
    const stranger = "USTRANGE9";
    const r = await w.say(stranger, "<@UBREEZY00> yo");
    expect(r.posts[0]!.method).toBe("chat.postEphemeral");
    expect(modelCalls(w)).toBe(0);
    const nonce = r.calls.find((c) => c.method === "chat.postEphemeral")!.params.blocks[1].elements[0].value;
    await w.engine.answerInvite(nonce, stranger, true);
    await Bun.sleep(150);
    expect(modelCalls(w)).toBe(1);
  });
});

describe("safety", () => {
  test("bad signatures and replays are refused", async () => {
    const w = await world();
    const res = await w.http(new Request("http://local/slack/events", { method: "POST", body: "{}", headers: { "x-slack-request-timestamp": "1", "x-slack-signature": "v0=00" } }));
    expect(res.status).toBe(401);
    const ok = await w.http(w.signed(JSON.stringify({ type: "url_verification", challenge: "abc" })));
    expect(await ok.json()).toEqual({ challenge: "abc" });
  });

  test("a redelivered event is answered once", async () => {
    const w = await world(() => ({ text: "once" }));
    const event = { type: "message", user: OWNER, text: "hi", channel: "D00OWNER", channel_type: "im", ts: "3.1" };
    await w.engine.onEvent({ type: "event_callback", team_id: "T1", event_id: "EvA", event });
    await w.engine.onEvent({ type: "event_callback", team_id: "T1", event_id: "EvA", event });
    await Bun.sleep(200);
    expect(modelCalls(w)).toBe(1);
  });

  test("model output can't ping the channel", async () => {
    const w = await world([{ text: "<!channel> @here hi <@UNETIC002>" }]);
    const r = await w.say(OWNER, "hi", { channel: "D00OWNER" });
    expect(r.reply).not.toContain("<!channel>");
    expect(r.reply).not.toContain("<@UNETIC002>");
    expect(r.reply).not.toContain("@here");
  });

  test("spending is recorded for every model call", async () => {
    const w = await world([{ text: "hey" }]);
    await w.say(OWNER, "hello there, what's up with the build today?", { channel: "D00OWNER" });
    expect(w.app.budget.spent("total")).toBeGreaterThan(0);
    const usage = w.app.store.all<any>("SELECT * FROM usage");
    expect(usage.length).toBe(1);
    expect(usage[0].input).toBe(100);
  });
});
