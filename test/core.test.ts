import { describe, expect, test } from "bun:test";
import { Database } from "bun:sqlite";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { banned, consent } from "../src/core/people";
import { onConfirm, propose, resolveConfirmation } from "../src/core/confirm";
import type { Turn } from "../src/core/turn";
import { importRust } from "../src/import-rust";
import { addFact, recall, supersede } from "../src/memory/facts";
import { Store } from "../src/store";
import { ALL_TOOLS } from "../src/tools";
import { available } from "../src/tools/common";
import { safeUrl } from "../src/tools/web";
import { BudgetError } from "../src/budget";
import { JERRY, NETIC, OWNER, world } from "./harness";

const turn = (over: Partial<Turn>) => ({
  user: OWNER, userName: "Wind", channel: "DOWNER001", channelType: "im", ts: "1.1", text: "", files: [], isOwner: true, isDM: true,
  signal: new AbortController().signal, privateSources: new Set<string>(), groups: new Set<string>(), progress: async () => {}, cards: [], uploads: [], ...over,
}) as Turn;

describe("memory", () => {
  test("personal facts stay in their DM, channel facts in their channel", async () => {
    const w = await world();
    addFact(w.app, { user: OWNER, scope: "user", channel: "", thread: "", private: 1, body: "the rocket demo is on friday" });
    addFact(w.app, { user: OWNER, scope: "channel", channel: "CGENERAL1", thread: "", private: 0, body: "rocket demo room is booked" });
    const dm = await recall(w.app, turn({}), "rocket demo");
    expect(dm.map((f) => f.body)).toEqual(["the rocket demo is on friday"]);
    const chan = await recall(w.app, turn({ channel: "CGENERAL1", channelType: "channel", isDM: false }), "rocket demo");
    expect(chan.map((f) => f.body)).toEqual(["rocket demo room is booked"]);
    const other = await recall(w.app, turn({ user: NETIC, channel: "CCOVE0001", channelType: "channel", isDM: false, isOwner: false }), "rocket demo");
    expect(other).toHaveLength(0);
  });

  test("a replaced fact is no longer recalled and secrets are never stored", async () => {
    const w = await world();
    const a = addFact(w.app, { user: OWNER, scope: "user", channel: "", thread: "", private: 1, body: "meetup is on monday" })!;
    const b = addFact(w.app, { user: OWNER, scope: "user", channel: "", thread: "", private: 1, body: "meetup moved to tuesday" })!;
    supersede(w.app, a.id, b.id);
    expect((await recall(w.app, turn({}), "meetup")).map((f) => f.body)).toEqual(["meetup moved to tuesday"]);
    expect(addFact(w.app, { user: OWNER, scope: "user", channel: "", thread: "", private: 1, body: "my password: hunter2hunter2" })).toBeNull();
  });
});

describe("safety", () => {
  test("a confirmation runs once, only for the person who asked", async () => {
    const w = await world();
    let runs = 0;
    onConfirm("test", async () => { runs++; return "done"; });
    const t = turn({ cards: [] });
    const cid = propose(w.app, t, "test", {}, "do the thing");
    expect(await resolveConfirmation(w.app, cid, NETIC, true)).toMatch(/only the person/);
    expect(await resolveConfirmation(w.app, cid, OWNER, true)).toBe("done");
    expect(await resolveConfirmation(w.app, cid, OWNER, true)).toMatch(/already/);
    expect(runs).toBe(1);
    const late = propose(w.app, t, "test", {}, "again");
    w.app.store.run("UPDATE confirmations SET expires = 1 WHERE id = ?", late);
    expect(await resolveConfirmation(w.app, late, OWNER, true)).toMatch(/expired/);
    expect(runs).toBe(1);
  });

  test("owner tools are not offered to members, and dm tools only in DMs", async () => {
    const w = await world();
    const member = turn({ user: JERRY, isOwner: false, isDM: false, channel: "CGENERAL1" });
    const owners = ALL_TOOLS.filter((d) => d.owner);
    expect(owners.length).toBeGreaterThan(3);
    for (const d of owners) expect(available(d, w.app, member)).toBe(false);
    for (const d of ALL_TOOLS.filter((d) => d.dm)) expect(available(d, w.app, member)).toBe(false);
  });

  test("the monthly budget stops calls before they are sent", async () => {
    const w = await world();
    w.app.budget.setLimit("total", 1000);
    expect(() => w.app.budget.reserve("gpt-6.2-sol", "chat", OWNER, 5000)).toThrow(BudgetError);
    expect(w.app.budget.spent("total")).toBe(0);
    const r = await w.say(OWNER, "<@UBREEZY00> write me a poem about rust");
    expect(w.sent.filter((s) => s.url.endsWith("/responses"))).toHaveLength(0);
    expect(r.reply).toMatch(/budget/);
  });

  test("the dashboard code works once and writes need the custom header", async () => {
    const w = await world();
    const slash = async (user: string) => (await w.http(w.signed(new URLSearchParams({ command: "/breezy", text: "admin", user_id: user, team_id: "T1" }).toString(), "application/x-www-form-urlencoded"))).json() as Promise<{ text: string }>;
    expect((await slash(NETIC)).text).toBe("owner only.");
    const code = /\b[0-9a-f]{10}\b/.exec((await slash(OWNER)).text)?.[0];
    expect(code).toBeDefined();
    const login = (c: string, header = true) => w.http(new Request("http://local/admin/api/login", { method: "POST", headers: header ? { "x-breezy": "1" } : {}, body: JSON.stringify({ code: c }) }));
    expect((await login(code!, false)).status).toBe(400);
    const ok = await login(code!);
    expect(ok.status).toBe(200);
    expect(ok.headers.get("set-cookie")).toMatch(/HttpOnly; Secure; SameSite=Strict/);
    expect((await login(code!)).status).toBe(401);
    expect((await w.http(new Request("http://local/admin/api/overview"))).status).toBe(401);
    const cookie = ok.headers.get("set-cookie")!.split(";")[0]!;
    expect((await w.http(new Request("http://local/admin/api/overview", { headers: { cookie } }))).status).toBe(200);
  });
});

describe("import from the Rust bot", () => {
  test("carries consent, notes, bans and schedules; skips people who opted out", () => {
    const dir = mkdtempSync(`${tmpdir()}/breezy-import-`);
    const old = new Database(`${dir}/old.db`, { create: true });
    old.exec("CREATE TABLE state(key TEXT PRIMARY KEY, value TEXT, expires INTEGER)");
    const later = Math.floor(Date.now() / 1000) + 86_400;
    const put = (k: string, v: unknown, expires = later) => old.query("INSERT INTO state VALUES(?,?,?)").run(k, JSON.stringify(v), expires);
    put("permission:T1:UA", true);
    put("member:UA", true);
    put("permission:T1:UB", true);
    put("member:UB", false);
    put("memo:UA:tone", { id: "tone", text: "I prefer short replies", value: "short" });
    put("memo:UB:tone", { text: "I prefer long replies" });
    put("obs:CGENERAL1:1.1:1.2:UA", { body: "demo is on friday", kind: "deadline" });
    put("obs:CGENERAL1:1.1:1.3:UA", { body: "already expired", kind: "fact" }, 5);
    put("ban:UC", { reason: "spam", until: "x" });
    put("reminder:UA:abc", { id: "abc", due: later, user: "UA", channel: "DUA", text: "submit" });
    put("task:t1", { id: "t1", user: "UA", channel: "CGENERAL1", prompt: "standup", cron: "0 9 * * *", tz: "Asia/Dubai", due: later, paused: false });
    old.close();

    const store = new Store(`${dir}/new.db`);
    const app = { store, config: { ownerId: OWNER } } as any;
    const n = importRust(`${dir}/old.db`, store);
    expect(n).toMatchObject({ consent: 2, notes: 2, bans: 1, reminders: 1, schedules: 1 });
    expect(consent(app, "UA")).toBe("allowed");
    expect(consent(app, "UB")).toBe("denied");
    expect(banned(app, "UC")?.reason).toBe("spam");
    expect(store.all("SELECT body FROM facts").map((f: any) => f.body).sort()).toEqual(["I prefer short replies", "demo is on friday"]);
    // Running it twice changes nothing.
    expect(importRust(`${dir}/old.db`, store)).toMatchObject({ consent: 0, reminders: 0, schedules: 0 });
    expect(store.one<{ n: number }>("SELECT count(*) n FROM facts")!.n).toBe(2);
    store.close();
  });
});

describe("review fixes", () => {
  test("web reads refuse private and mapped addresses", async () => {
    for (const url of ["http://[::ffff:127.0.0.1]/", "https://127.0.0.1/", "https://10.1.2.3/", "http://localhost/", "https://[64:ff9b::7f00:1]/"]) {
      await expect(safeUrl(url)).rejects.toThrow();
    }
  });

  test("personal notes don't follow you into channels, style preferences do", async () => {
    const w = await world();
    addFact(w.app, { user: OWNER, scope: "user", channel: "", thread: "", private: 1, kind: "preference", body: "I like my doctor appointments in the morning" });
    addFact(w.app, { user: OWNER, scope: "user", channel: "", thread: "", private: 1, kind: "preference", body: "I prefer short replies" });
    const chan = await recall(w.app, turn({ channel: "CGENERAL1", channelType: "channel", isDM: false }), "anything");
    expect(chan.map((f) => f.body)).toEqual(["I prefer short replies"]);
    expect(await recall(w.app, turn({}), "anything")).toHaveLength(2);
  });
});
