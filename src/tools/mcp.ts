// A person's own MCP servers (streamable HTTP). Tokens are sealed like GitHub
// ones, only their owner sees the tools, and anything that isn't marked
// read-only waits for a click.
import { z } from "zod";
import { propose } from "../core/confirm";
import type { App } from "../core/turn";
import { id, now } from "../store";
import { cut } from "../slack/text";
import type { Def } from "./common";
import { open, seal } from "./github";
import { safeUrl } from "./web";

export interface McpTool { name: string; description: string; schema: unknown; readOnly: boolean }
export interface Server { id: string; user: string; name: string; url: string; token: string | null; tools: string; error: string | null; created: number }

const PROTOCOL = "2025-06-18";

async function session(app: App, url: string, token: string | null) {
  const target = (await safeUrl(url)).href;
  let sessionId = "";
  let seq = 0;
  const send = async (method: string, params: unknown, notify = false): Promise<any> => {
    const rid = notify ? undefined : ++seq;
    const res = await app.fetch(target, {
      method: "POST", redirect: "error",
      headers: { "content-type": "application/json", accept: "application/json, text/event-stream", "mcp-protocol-version": PROTOCOL, ...(token ? { authorization: `Bearer ${token}` } : {}), ...(sessionId ? { "mcp-session-id": sessionId } : {}) },
      body: JSON.stringify({ jsonrpc: "2.0", ...(rid ? { id: rid } : {}), method, params }),
      signal: AbortSignal.timeout(25_000),
    });
    if (!res.ok) throw new Error(res.status === 401 ? "the server rejected the token" : `the server answered ${res.status}`);
    sessionId = res.headers.get("mcp-session-id") ?? sessionId;
    if (notify) { await res.body?.cancel(); return; }
    const text = await readCapped(res, rid!);
    const message = (res.headers.get("content-type") ?? "").includes("event-stream")
      ? text.split("\n").filter((l) => l.startsWith("data:")).map((l) => { try { return JSON.parse(l.slice(5)); } catch { return null; } }).find((m) => m?.id === rid)
      : JSON.parse(text);
    if (!message) throw new Error("no answer from the server");
    if (message.error) throw new Error(cut(String(message.error.message ?? "server error"), 200));
    return message.result;
  };
  await send("initialize", { protocolVersion: PROTOCOL, capabilities: {}, clientInfo: { name: "breezy", version: "1" } });
  await send("notifications/initialized", {}, true);
  return send;
}

// Stop at 1 MB, or as soon as the awaited answer has arrived on a stream.
async function readCapped(res: Response, rid: number): Promise<string> {
  let out = "";
  const decoder = new TextDecoder();
  for await (const chunk of res.body as any as AsyncIterable<Uint8Array>) {
    out += decoder.decode(chunk, { stream: true });
    if (out.length > 1_000_000) throw new Error("the server's answer is too big");
    if (out.includes("data:") && new RegExp(`"id"\\s*:\\s*${rid}[,}]`).test(out) && out.endsWith("\n\n")) break;
  }
  return out;
}

export const serversOf = (app: App, user: string) => app.store.all<Server>("SELECT * FROM servers WHERE user = ? ORDER BY name", user);
const toolsOf = (s: Server) => JSON.parse(s.tools) as McpTool[];
const tokenOf = (app: App, s: Server) => (s.token ? open<string>(app, s.user, s.token) : null);

export async function addServer(app: App, user: string, name: string, url: string, token: string): Promise<number> {
  const slug = name.toLowerCase().replace(/[^a-z0-9-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 24);
  if (!slug) throw new Error("give it a name");
  if (serversOf(app, user).length >= 5 && !serversOf(app, user).some((s) => s.name === slug)) throw new Error("5 servers is the limit");
  const sealed = token ? seal(app, user, token) : null;
  const send = await session(app, url, token || null);
  const tools: McpTool[] = [];
  let cursor: string | undefined;
  for (let i = 0; i < 5; i++) {
    const r = await send("tools/list", cursor ? { cursor } : {});
    for (const t of r.tools ?? []) tools.push({ name: String(t.name), description: cut(String(t.description ?? ""), 300), schema: t.inputSchema, readOnly: t.annotations?.readOnlyHint === true && t.annotations?.destructiveHint !== true });
    cursor = r.nextCursor;
    if (!cursor) break;
  }
  app.store.run("INSERT INTO servers(id, user, name, url, token, tools, created) VALUES(?,?,?,?,?,?,?) ON CONFLICT(user, name) DO UPDATE SET url = excluded.url, token = excluded.token, tools = excluded.tools, error = NULL",
    id(), user, slug, url, sealed, JSON.stringify(tools.slice(0, 80)), now());
  app.store.audit(user, "mcp_add", slug);
  return tools.length;
}

export function removeServer(app: App, user: string, sid: string) {
  if (app.store.run("DELETE FROM servers WHERE id = ? AND user = ?", sid, user).changes) app.store.audit(user, "mcp_remove", sid);
}

export async function callTool(app: App, user: string, server: string, tool: string, args: unknown): Promise<string> {
  const s = serversOf(app, user).find((x) => x.name === server);
  if (!s) throw new Error("no server by that name");
  const send = await session(app, s.url, tokenOf(app, s));
  const r = await send("tools/call", { name: tool, arguments: args ?? {} });
  app.store.audit(user, "mcp_call", `${server}.${tool}`);
  const text = (r.content ?? []).map((c: any) => (c.type === "text" ? c.text : `[${c.type}]`)).join("\n") || JSON.stringify(r.structuredContent ?? {});
  return cut(r.isError ? `error: ${text}` : text, 6000);
}

export const mcpTools: Def[] = [
  {
    name: "mcp", group: "mcp",
    description: "Use the requester's connected MCP servers. op tools: list a server's tools (give tool for its input schema). op call: run one with JSON args.",
    input: z.object({ op: z.enum(["servers", "tools", "call"]), server: z.string().optional(), tool: z.string().optional(), args: z.string().max(8000).optional() }),
    progress: (a) => (a.op === "call" ? `using ${a.server}` : "checking connections"),
    run: async (a, { app, turn }) => {
      // A personal server's names, tools and results stay out of channels.
      if (!turn.isDM) return { error: "ask me in a DM to use your connections" };
      const mine = serversOf(app, turn.user);
      if (a.op === "servers") return mine.map((s) => ({ name: s.name, tools: toolsOf(s).length }));
      const s = mine.find((x) => x.name === a.server);
      if (!s) return { error: mine.length ? `your servers: ${mine.map((x) => x.name).join(", ")}` : "no servers connected. add one in my Home tab." };
      const tools = toolsOf(s);
      if (a.op === "tools") {
        if (a.tool) return tools.find((t) => t.name === a.tool) ?? { error: "no tool by that name" };
        return tools.map((t) => ({ name: t.name, about: cut(t.description, 120) }));
      }
      const t = tools.find((x) => x.name === a.tool);
      if (!t) return { error: "no tool by that name" };
      let args: unknown = {};
      try { args = a.args ? JSON.parse(a.args) : {}; } catch { return { error: "args must be JSON" }; }
      turn.privateSources.add(turn.channel);
      if (t.readOnly) return callTool(app, turn.user, s.name, t.name, args);
      propose(app, turn, "mcp", { server: s.name, tool: t.name, args }, `run \`${t.name}\` on ${s.name}?\n\`\`\`${cut(JSON.stringify(args, null, 1), 2000)}\`\`\``, "Run");
      return { waiting: "they have a Run button" };
    },
  },
];
