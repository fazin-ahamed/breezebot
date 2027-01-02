import { describe, expect, test } from "bun:test";
import { crc32, deflateRawSync } from "node:zlib";
import type { Turn } from "../src/core/turn";
import { messageText } from "../src/slack/message";
import { officeText } from "../src/slack/files";
import { addServer, callTool, serversOf } from "../src/tools/mcp";
import { collect } from "../src/tools/audit";
import { saveSkill, skills } from "../src/tools/skills";
import { newAdminCode } from "../src/admin/api";
import { setConsent } from "../src/core/people";
import { addFact } from "../src/memory/facts";
import { JERRY, NETIC, OWNER, world } from "./harness";

const turn = (over: Partial<Turn>) => ({
  user: OWNER, userName: "Wind", channel: "DOWNER001", channelType: "im", ts: "1.1", text: "", files: [], isOwner: true, isDM: true,
  signal: new AbortController().signal, privateSources: new Set<string>(), groups: new Set<string>(), progress: async () => {}, cards: [], uploads: [], ...over,
}) as Turn;

// A minimal zip, enough to stand in for an Office file.
function zip(files: Record<string, string>): Uint8Array {
  const locals: Buffer[] = [], central: Buffer[] = [];
  let offset = 0;
  for (const [name, content] of Object.entries(files)) {
    const raw = Buffer.from(content), packed = deflateRawSync(raw), n = Buffer.from(name);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0); local.writeUInt16LE(8, 8); local.writeUInt32LE(crc32(raw), 14);
    local.writeUInt32LE(packed.length, 18); local.writeUInt32LE(raw.length, 22); local.writeUInt16LE(n.length, 26);
    const entry = Buffer.alloc(46);
    entry.writeUInt32LE(0x02014b50, 0); entry.writeUInt16LE(8, 10); entry.writeUInt32LE(packed.length, 20);
    entry.writeUInt32LE(raw.length, 24); entry.writeUInt16LE(n.length, 28); entry.writeUInt32LE(offset, 42);
    locals.push(local, n, packed);
    central.push(entry, n);
    offset += 30 + n.length + packed.length;
  }
  const dir = Buffer.concat(central), end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(Object.keys(files).length, 10); end.writeUInt32LE(dir.length, 12); end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, dir, end]);
}

describe("slack reading", () => {
  test("shared messages, previews and blocks come through as text", () => {
    const text = messageText({
      text: "look at this",
      attachments: [
        { is_share: true, author_id: NETIC, channel_id: "CGENERAL1", text: "ship it friday" },
        { from_url: "https://example.com/a", title: "A page", text: "about things" },
      ],
    });
    expect(text).toContain(`[shared message from <@${NETIC}> in <#CGENERAL1>]\nship it friday`);
    expect(text).toContain("[link preview https://example.com/a]");
    expect(messageText({ blocks: [{ type: "rich_text", elements: [{ type: "rich_text_section", elements: [{ type: "text", text: "from a block" }] }] }] })).toBe("from a block");
  });

  test("word and slide files are read", () => {
    const docx = zip({ "word/document.xml": "<w:document><w:p><w:t>Plan &amp; budget</w:t></w:p><w:p><w:t>Line two</w:t></w:p></w:document>" });
    expect(officeText(docx, "docx")).toBe("Plan & budget\nLine two");
    const pptx = zip({ "ppt/slides/slide2.xml": "<a:t>second</a:t>", "ppt/slides/slide1.xml": "<a:t>first</a:t>" });
    expect(officeText(pptx, "pptx")).toBe("slide 1: first\nslide 2: second");
  });
});

describe("commands and skills", () => {
  test("shortcuts answer without a model call, and owner ones are owner only", async () => {
    const w = await world();
    const help = await w.say(OWNER, "<@UBREEZY00> !help");
    expect(help.reply).toContain("!remind");
    const denied = await w.say(NETIC, "<@UBREEZY00> !quiet 22-07");
    expect(w.app.store.get("quiet")).toBeFalsy();
    expect(denied.reply).not.toContain("22-07 Dubai");
    await w.say(OWNER, "<@UBREEZY00> !quiet 22-07");
    expect(w.app.store.get("quiet")).toEqual([22, 7]);
    expect(w.sent.filter((s) => s.url.endsWith("/responses"))).toHaveLength(0);
  });

  test("a skill can't hold a secret and shows up by name", async () => {
    const w = await world();
    expect(saveSkill(w.app, OWNER, "deploy", "when deploying", "use password: hunter2hunter2")).toMatch(/secret/);
    expect(saveSkill(w.app, OWNER, "weekly", "when asked for the weekly", "read #loadout")).toBeNull();
    expect(skills(w.app).map((s) => s.name)).toEqual(["weekly"]);
  });
});

describe("audit", () => {
  test("a channel audit skips people who opted out", async () => {
    const w = await world();
    const ts = (n: number) => `${Math.floor(Date.now() / 1000) - n}.000100`;
    w.channels.CGENERAL1!.messages.push({ ts: ts(100), user: NETIC, text: "i'll send the slides" }, { ts: ts(90), user: JERRY, text: "keep me out of it" });
    setConsent(w.app, JERRY, false);
    const got = await collect(w.app, turn({ channel: "CGENERAL1", channelType: "channel", isDM: false }), { kind: "channel", id: "CGENERAL1" }, 7, async () => {});
    expect(got.items.map((i) => i.text)).toEqual(["i'll send the slides"]);
    expect(got.private).toBe(false);
  });

  test("a member can't audit a private channel they aren't in", async () => {
    const w = await world();
    const t = turn({ user: JERRY, isOwner: false, isDM: false, channel: "CGENERAL1", channelType: "channel" });
    await expect(collect(w.app, t, { kind: "channel", id: "GSECRET01" }, 7, async () => {})).rejects.toThrow();
  });
});

describe("mcp", () => {
  test("lists tools, seals the token and marks which only read", async () => {
    const w = await world();
    w.app.config.credentialsKey = Buffer.alloc(32, 7).toString("base64");
    const seen: string[] = [];
    const real = w.app.fetch;
    w.app.fetch = (async (input: any, init?: any) => {
      if (!String(input).startsWith("https://93.184.216.34/")) return real(input, init);
      const body = JSON.parse(String(init.body));
      seen.push(`${body.method} ${init.headers.authorization}`);
      const result = body.method === "tools/list" ? { tools: [{ name: "search", annotations: { readOnlyHint: true } }, { name: "wipe" }] }
        : body.method === "tools/call" ? { content: [{ type: "text", text: "found 3" }] } : {};
      return Response.json({ jsonrpc: "2.0", id: body.id, result });
    }) as typeof fetch;
    expect(await addServer(w.app, OWNER, "My Notes", "https://93.184.216.34/mcp", "tok-123")).toBe(2);
    const server = serversOf(w.app, OWNER)[0]!;
    expect(server.name).toBe("my-notes");
    expect(server.token).not.toContain("tok-123");
    expect(JSON.parse(server.tools).map((t: any) => [t.name, t.readOnly])).toEqual([["search", true], ["wipe", false]]);
    expect(await callTool(w.app, OWNER, "my-notes", "search", {})).toContain("found 3");
    expect(seen.at(-1)).toBe("tools/call Bearer tok-123");
    await expect(callTool(w.app, NETIC, "my-notes", "search", {})).rejects.toThrow(/no server/);
  });
});

describe("dashboard", () => {
  async function signIn() {
    const w = await world();
    const login = await w.http(new Request("http://local/admin/api/login", { method: "POST", headers: { "x-breezy": "1" }, body: JSON.stringify({ code: newAdminCode(w.app) }) }));
    const cookie = login.headers.get("set-cookie")!.split(";")[0]!;
    const get = (route: string) => w.http(new Request(`http://local/admin/api/${route}`, { headers: { cookie } }));
    const post = (route: string, body: unknown) => w.http(new Request(`http://local/admin/api/${route}`, { method: "POST", headers: { cookie, "x-breezy": "1" }, body: JSON.stringify(body) }));
    return { w, get, post };
  }

  test("every page loads and never carries another member's words", async () => {
    const { w, get } = await signIn();
    addFact(w.app, { user: NETIC, scope: "user", channel: "", thread: "", private: 1, body: "netic's private thing" });
    w.app.store.run("INSERT INTO schedules(id,kind,user,channel,thread,prompt,spec,next,created) VALUES('s','reminder',?,'C','','netic reminder words','{}',1,1)", NETIC);
    w.app.store.run("INSERT INTO jobs(id,user,channel,thread,goal,steps,status,result,created,updated) VALUES('j',?,'C','','netic goal words','[\"netic step words\"]','done','netic result words',1,1)", NETIC);
    for (const route of ["overview", "turns", "people", "memory", "work", "skills", "controls", "activity", "system"]) {
      const res = await get(route);
      expect(`${route} ${res.status}`).toBe(`${route} 200`);
      expect(await res.text()).not.toMatch(/netic(&#39;|')?s private thing|netic (reminder|goal|step|result) words/);
    }
  });

  test("settings save, bad values are ignored, and bans work", async () => {
    const { w, post } = await signIn();
    await post("controls", { quiet: [23, 7], footer: false });
    expect(w.app.store.get("quiet")).toEqual([23, 7]);
    expect(w.app.store.get("footer:off")).toBeTruthy();
    await post("controls", { quiet: [5, 99] });
    expect(w.app.store.get("quiet")).toEqual([23, 7]);
    await post("controls", { ban: NETIC, length: "1d" });
    expect(w.app.store.get(`ban:${NETIC}`)).toBeTruthy();
    await post("controls", { ban: OWNER });
    expect(w.app.store.get(`ban:${OWNER}`)).toBeFalsy();
    expect((await post("skills", { name: "Bad Name!", about: "x", body: "y" })).status).toBe(400);
    expect((await post("skills", { name: "ok-name", about: "x", body: "y" })).status).toBe(200);
  });
});
