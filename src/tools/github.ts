// GitHub reading and confirmed writes, with the requester's own account when
// they connected one, otherwise public data (and the owner's token for the
// owner, writes limited to GITHUB_REPOS).
import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import { z } from "zod";
import { AccessError } from "../core/access";
import { propose } from "../core/confirm";
import type { App, Turn } from "../core/turn";
import { now } from "../store";
import { cut } from "../slack/text";
import type { Ctx, Def } from "./common";

export const validRepo = (r: string) => /^[A-Za-z0-9][\w.-]{0,38}\/[\w.-]{1,100}$/.test(r) && !r.split("/")[1]!.startsWith("..");
export const safePath = (p: string) => p.length <= 300 && !p.startsWith("/") && !p.split("/").some((s) => s === ".." || s === ".") && !/[\0\\?#]/.test(p);

// ---- per-member accounts (device flow), encrypted at rest ----
function key(app: App): Buffer {
  const k = Buffer.from(app.config.credentialsKey, "base64");
  if (k.length !== 32) throw new Error("GitHub sign-in isn't set up (CREDENTIALS_KEY)");
  return k;
}
export function seal(app: App, user: string, value: unknown): string {
  const iv = randomBytes(12);
  const c = createCipheriv("aes-256-gcm", key(app), iv);
  c.setAAD(Buffer.from(user));
  const data = Buffer.concat([c.update(JSON.stringify(value)), c.final()]);
  return Buffer.concat([iv, c.getAuthTag(), data]).toString("base64");
}
export function open<T>(app: App, user: string, sealed: string): T {
  const raw = Buffer.from(sealed, "base64");
  const d = createDecipheriv("aes-256-gcm", key(app), raw.subarray(0, 12));
  d.setAAD(Buffer.from(user));
  d.setAuthTag(raw.subarray(12, 28));
  return JSON.parse(Buffer.concat([d.update(raw.subarray(28)), d.final()]).toString());
}
export interface Account { token: string; login: string; refresh?: string; expires?: number }

export async function account(app: App, user: string): Promise<Account | null> {
  const sealed = app.store.get<string>(`github:${user}`);
  if (!sealed) return null;
  const a = open<Account>(app, user, sealed);
  if (!a.expires || a.expires > now() + 60_000) return a;
  if (!a.refresh) return null;
  const r: any = await (await app.fetch("https://github.com/login/oauth/access_token", {
    method: "POST", headers: { accept: "application/json", "content-type": "application/json" },
    body: JSON.stringify({ client_id: app.config.githubClientId, client_secret: app.config.githubClientSecret, grant_type: "refresh_token", refresh_token: a.refresh }),
  })).json();
  if (!r.access_token) { app.store.del(`github:${user}`); return null; }
  const next = { token: r.access_token, login: a.login, refresh: r.refresh_token, expires: r.expires_in ? now() + r.expires_in * 1000 : undefined };
  app.store.put(`github:${user}`, seal(app, user, next));
  return next;
}

export async function startDeviceFlow(app: App, user: string, notify: (text: string) => Promise<void>): Promise<string> {
  key(app);
  const r: any = await (await app.fetch("https://github.com/login/device/code", {
    method: "POST", headers: { accept: "application/json", "content-type": "application/json" },
    body: JSON.stringify({ client_id: app.config.githubClientId }),
  })).json();
  if (!r.device_code) throw new Error(r.error_description ?? "GitHub refused the sign-in");
  void (async () => {
    let wait = (r.interval ?? 5) * 1000;
    const until = now() + Math.min(r.expires_in ?? 900, 900) * 1000;
    while (now() < until) {
      await new Promise((done) => setTimeout(done, wait).unref?.());
      const t: any = await (await app.fetch("https://github.com/login/oauth/access_token", {
        method: "POST", headers: { accept: "application/json", "content-type": "application/json" },
        body: JSON.stringify({ client_id: app.config.githubClientId, device_code: r.device_code, grant_type: "urn:ietf:params:oauth:grant-type:device_code" }),
      })).json().catch(() => ({}));
      if (t.access_token) {
        const me = await api(app, t.access_token, "GET", "/user");
        app.store.put(`github:${user}`, seal(app, user, { token: t.access_token, login: me.login, refresh: t.refresh_token, expires: t.expires_in ? now() + t.expires_in * 1000 : undefined }));
        app.store.audit(user, "github_connected");
        return notify(`github connected as \`${me.login}\``);
      }
      if (t.error === "slow_down") wait += 5000;
      else if (t.error && t.error !== "authorization_pending") return notify("github sign-in was cancelled or expired.");
    }
  })().catch((e) => console.warn("device flow:", e.message));
  return `open ${r.verification_uri} and enter \`${r.user_code}\``;
}

export async function api(app: App, token: string | null, method: string, path: string, body?: unknown, accept = "application/vnd.github+json"): Promise<any> {
  const res = await app.fetch(`https://api.github.com${path}`, {
    method,
    headers: { accept, "user-agent": "Breezy-Slack-bot", "x-github-api-version": "2022-11-28", ...(token ? { authorization: `Bearer ${token}` } : {}), ...(body ? { "content-type": "application/json" } : {}) },
    body: body ? JSON.stringify(body) : undefined,
    signal: AbortSignal.timeout(15_000),
    redirect: "follow",
  });
  if (!res.ok) {
    const e: any = await res.json().catch(() => ({}));
    throw new Error(res.status === 404 ? "not found (or no access)" : `github ${res.status}: ${cut(e.message ?? "", 120)}`);
  }
  if (res.status === 204) return {};
  return accept.includes("json") ? res.json() : res.text();
}

// Which token reads this repo, and whether the requester may see it here.
export async function readerFor(ctx: Ctx, repo: string): Promise<{ token: string | null; info: any }> {
  if (!validRepo(repo)) throw new Error("give a repo as owner/name");
  const own = await account(ctx.app, ctx.turn.user);
  const listed = ctx.turn.isOwner && ctx.app.config.githubRepos.some((r) => r.toLowerCase() === repo.toLowerCase());
  const shared = ctx.app.config.githubToken || null;
  const token = own?.token ?? shared;
  const info = await api(ctx.app, token, "GET", `/repos/${repo}`);
  if (info.private) {
    if (!own && !listed) throw new AccessError("that repo is private. connect your GitHub in my Home tab.");
    if (!ctx.turn.isDM) throw new AccessError("i only read private repos in a DM.");
  }
  return { token, info };
}

const decode = (content: string) => Buffer.from(content, "base64").toString("utf8");

const issueRow = (i: any) => ({ n: i.number, title: cut(i.title, 120), state: i.state, by: i.user?.login, updated: i.updated_at?.slice(0, 10), url: i.html_url, ...(i.pull_request ? { pr: true } : {}) });

async function read(a: any, ctx: Ctx) {
  const { token, info } = await readerFor(ctx, a.repo);
  const base = `/repos/${a.repo}`;
  const get = (p: string) => api(ctx.app, token, "GET", p);
  const ref = a.ref ? `?ref=${encodeURIComponent(a.ref)}` : "";
  switch (a.op) {
    case "info": return { name: info.full_name, description: info.description, default_branch: info.default_branch, private: info.private, stars: info.stargazers_count, open_issues: info.open_issues_count, language: info.language, pushed: info.pushed_at, url: info.html_url };
    case "tree": {
      const t = await get(`${base}/git/trees/${encodeURIComponent(a.ref ?? info.default_branch)}?recursive=1`);
      const paths = t.tree.filter((e: any) => e.type === "blob" && (!a.path || e.path.startsWith(a.path))).map((e: any) => e.path);
      return { truncated: t.truncated || paths.length > 300, paths: paths.slice(0, 300) };
    }
    case "file": {
      if (!a.path || !safePath(a.path)) throw new Error("give a file path");
      const f = await get(`${base}/contents/${a.path.split("/").map(encodeURIComponent).join("/")}${ref}`);
      if (Array.isArray(f)) return { entries: f.map((e: any) => `${e.type} ${e.path}`) };
      if (f.size > 200_000) return { error: "file is too big; ask for a narrower part with sandbox search" };
      const lines = decode(f.content).split("\n");
      const start = Math.max(1, a.line ?? 1);
      let out = "";
      let n = start;
      for (; n <= lines.length && out.length < 7500; n++) out += `${n}| ${lines[n - 1]}\n`;
      return { path: f.path, url: `${f.html_url}#L${start}`, lines: lines.length, next_line: n <= lines.length ? n : null, text: out };
    }
    case "search_code": {
      if (!a.query) throw new Error("give a query");
      if (!token) return { error: "code search needs a connected GitHub account" };
      // Qualifiers like repo: or org: are OR-ed by GitHub and could reach other repos.
      const terms = String(a.query).split(/\s+/).filter((t) => !t.includes(":")).join(" ").trim();
      if (!terms) throw new Error("give plain search words");
      const r = await get(`/search/code?q=${encodeURIComponent(`${terms} repo:${a.repo}`)}&per_page=10`);
      return r.items.map((i: any) => ({ path: i.path, url: i.html_url }));
    }
    case "issues": return (await get(`${base}/issues?state=${a.state ?? "open"}&per_page=20`)).filter((i: any) => !i.pull_request).map(issueRow);
    case "prs": return (await get(`${base}/pulls?state=${a.state ?? "open"}&per_page=20`)).map(issueRow);
    case "issue":
    case "pr": {
      if (!a.number) throw new Error("give a number");
      const item = await get(`${base}/${a.op === "pr" ? "pulls" : "issues"}/${a.number}`);
      const comments = await get(`${base}/issues/${a.number}/comments?per_page=15`);
      return { ...issueRow(item), body: cut(item.body ?? "", 2500), ...(a.op === "pr" ? { merged: item.merged, mergeable: item.mergeable_state, head: item.head?.sha, base: item.base?.ref, changed: item.changed_files } : {}), comments: comments.map((c: any) => ({ by: c.user?.login, body: cut(c.body ?? "", 400) })) };
    }
    case "pr_files": {
      const files = await get(`${base}/pulls/${a.number}/files?per_page=30`);
      let budget = 7000;
      return files.map((f: any) => { const patch = cut(f.patch ?? "", Math.min(1500, budget)); budget = Math.max(0, budget - patch.length); return { path: f.filename, status: f.status, plus: f.additions, minus: f.deletions, patch }; });
    }
    case "checks": {
      const sha = a.ref ?? (a.number ? (await get(`${base}/pulls/${a.number}`)).head.sha : info.default_branch);
      const r = await get(`${base}/commits/${encodeURIComponent(sha)}/check-runs?per_page=30`);
      return r.check_runs.map((c: any) => ({ name: c.name, status: c.status, conclusion: c.conclusion, url: c.html_url }));
    }
    case "commits": return (await get(`${base}/commits?per_page=15${a.ref ? `&sha=${encodeURIComponent(a.ref)}` : ""}${a.path ? `&path=${encodeURIComponent(a.path)}` : ""}`)).map((c: any) => ({ sha: c.sha.slice(0, 10), message: cut(c.commit.message.split("\n")[0], 100), by: c.commit.author?.name, date: c.commit.author?.date?.slice(0, 10) }));
    case "compare": {
      const r = await get(`${base}/compare/${encodeURIComponent(a.path ?? info.default_branch)}...${encodeURIComponent(a.ref ?? info.default_branch)}`);
      return { ahead: r.ahead_by, behind: r.behind_by, files: r.files?.slice(0, 30).map((f: any) => `${f.status} ${f.filename}`) };
    }
    default: throw new Error("unknown operation");
  }
}

// ---- writes: always a one-use confirmation by the same person ----
export const WRITE_OPS = ["create_issue", "comment", "edit", "close", "reopen", "label", "unlabel", "assign", "reviewers", "create_pr"] as const;

export async function writerFor(app: App, turn: Pick<Turn, "user" | "isOwner">, repo: string): Promise<string> {
  const own = await account(app, turn.user);
  if (own) return own.token;
  if (turn.isOwner && app.config.githubToken && app.config.githubRepos.some((r) => r.toLowerCase() === repo.toLowerCase())) return app.config.githubToken;
  throw new AccessError("connect your GitHub in my Home tab first.");
}

export async function executeWrite(app: App, user: string, isOwner: boolean, p: any): Promise<string> {
  const token = await writerFor(app, { user, isOwner }, p.repo);
  const base = `/repos/${p.repo}`;
  const call = (m: string, path: string, body?: unknown) => api(app, token, m, path, body);
  let r: any;
  switch (p.op) {
    case "create_issue": r = await call("POST", `${base}/issues`, { title: p.title, body: p.body }); break;
    case "comment": r = await call("POST", `${base}/issues/${p.number}/comments`, { body: p.body }); break;
    case "edit": r = await call("PATCH", `${base}/issues/${p.number}`, { ...(p.title ? { title: p.title } : {}), ...(p.body ? { body: p.body } : {}) }); break;
    case "close": case "reopen": r = await call("PATCH", `${base}/issues/${p.number}`, { state: p.op === "close" ? "closed" : "open" }); break;
    case "label": r = await call("POST", `${base}/issues/${p.number}/labels`, { labels: p.values }); break;
    case "unlabel": for (const v of p.values) await call("DELETE", `${base}/issues/${p.number}/labels/${encodeURIComponent(v)}`); break;
    case "assign": r = await call("POST", `${base}/issues/${p.number}/assignees`, { assignees: p.values }); break;
    case "reviewers": r = await call("POST", `${base}/pulls/${p.number}/requested_reviewers`, { reviewers: p.values }); break;
    case "create_pr": r = await call("POST", `${base}/pulls`, { title: p.title, body: p.body, head: p.head, base: p.base, draft: true }); break;
    default: throw new Error("unknown write");
  }
  app.store.audit(user, "github_write", `${p.op} ${p.repo} ${p.number ?? ""}`);
  return r?.html_url ? `done: ${r.html_url}` : "done.";
}

export const githubTools: Def[] = [
  {
    name: "github", group: "github",
    description: "Read a GitHub repo: info, tree (paths, optional prefix in path), file (path, line), search_code, issues, prs, issue/pr (number), pr_files, checks, commits, compare (path=base, ref=head).",
    input: z.object({
      op: z.enum(["info", "tree", "file", "search_code", "issues", "prs", "issue", "pr", "pr_files", "checks", "commits", "compare"]),
      repo: z.string().describe("owner/name"), path: z.string().optional(), ref: z.string().optional(), number: z.number().int().optional(),
      query: z.string().optional(), line: z.number().int().optional(), state: z.enum(["open", "closed", "all"]).optional(),
    }),
    progress: (a) => `reading ${a.repo}${a.path ? ` ${a.path}` : a.number ? ` #${a.number}` : ` (${a.op})`}`,
    run: read,
  },
  {
    name: "github_write", group: "github",
    description: "Propose a GitHub change (issue, comment, edit, close/reopen, labels, assignees, reviewers, draft PR from an existing branch). The person must press Confirm; never claim it happened.",
    input: z.object({
      op: z.enum(WRITE_OPS), repo: z.string(), number: z.number().int().optional(), title: z.string().max(200).optional(), body: z.string().max(6000).optional(),
      values: z.array(z.string()).max(10).optional(), head: z.string().optional(), base: z.string().optional(),
    }),
    dm: true,
    run: async (a, ctx) => {
      if (!validRepo(a.repo)) throw new Error("give a repo as owner/name");
      await writerFor(ctx.app, ctx.turn, a.repo);
      const what = `${a.op.replace("_", " ")} on ${a.repo}${a.number ? ` #${a.number}` : ""}`;
      const preview = [a.title && `*${a.title}*`, a.body && cut(a.body, 1500), a.values?.join(", "), a.head && `${a.head} → ${a.base}`].filter(Boolean).join("\n");
      propose(ctx.app, ctx.turn, "github", a, `${what}\n${preview}`);
      return { waiting: "the person has a Confirm button. nothing changed yet." };
    },
  },
];
