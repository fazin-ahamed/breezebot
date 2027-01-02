// Knowing itself, and fixing itself: self-fixes are tested on the sandbox VM and
// opened as a PR only when every check passes. Merging and deploying stay
// with the owner.
import { z } from "zod";
import { budgetText } from "../core/capabilities";
import { propose } from "../core/confirm";
import type { App } from "../core/turn";
import { cut } from "../slack/text";
import { api, safePath } from "./github";
import { runInVm, vmSecondsToday, vmState } from "./sandbox";
import type { Def } from "./common";

export const VERSION = "0.5.0-mastra";

interface Edit { path: string; find?: string; replace: string }

// Apply edits to file contents; each "find" must match exactly once.
export function applyEdit(current: string | null, e: Edit): string {
  if (e.find === undefined) return e.replace;
  if (current === null) throw new Error(`${e.path} doesn't exist`);
  const first = current.indexOf(e.find);
  if (first < 0 || current.indexOf(e.find, first + 1) >= 0) throw new Error(`the text to replace in ${e.path} must appear exactly once`);
  return current.slice(0, first) + e.replace + current.slice(first + e.find.length);
}

// The safety checks, and this list, can only be changed by hand.
const protectedPath = (p: string) => /^(\.github\/|deploy\/|\.env|slack-manifest|package\.json$|bun\.lock|src\/admin\/)|(^|\/)(budget|consent|confirm|access|verify|people|self|github|sandbox)\.(ts|rs)$/.test(p);

export async function prepareFix(app: App, edits: Edit[]) {
  const repo = app.config.selfRepo;
  const token = app.config.githubToken;
  if (!token) throw new Error("no GitHub token configured for my repo");
  const info = await api(app, token, "GET", `/repos/${repo}`);
  const head = await api(app, token, "GET", `/repos/${repo}/git/ref/heads/${info.default_branch}`);
  const sha = head.object.sha as string;
  const files: { path: string; content: string }[] = [];
  for (const e of edits) {
    if (!safePath(e.path) || protectedPath(e.path)) throw new Error(`${e.path} is a protected file; the owner has to change it by hand`);
    let current = files.find((f) => f.path === e.path)?.content ?? null;
    if (current === null) {
      try { const f = await api(app, token, "GET", `/repos/${repo}/contents/${e.path}?ref=${sha}`); current = Buffer.from(f.content, "base64").toString("utf8"); }
      catch { current = null; }
    }
    const next = applyEdit(current, e);
    const existing = files.find((f) => f.path === e.path);
    if (existing) existing.content = next; else files.push({ path: e.path, content: next });
  }
  return { repo, sha, base: info.default_branch as string, files };
}

export function testScript(repo: string, sha: string, files: { path: string; content: string }[], command: string): string {
  const writes = files.map((f) => `mkdir -p "$(dirname '${f.path.replaceAll("'", "")}')" && printf %s ${Buffer.from(f.content).toString("base64")} | base64 -d > '${f.path.replaceAll("'", "")}'`).join("\n");
  return `d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
git clone -q https://github.com/${repo}.git "$d/repo"
cd "$d/repo"
git checkout -q ${sha}
${writes}
git diff --check
${command}`;
}

export const defaultTest = "if [ -f package.json ] && grep -q '\"test\"' package.json; then bun install --frozen-lockfile && bun run typecheck && bun test; else cargo test --offline --locked 2>/dev/null || cargo test --locked; fi";

export async function openPr(app: App, fix: { repo: string; sha: string; base: string; files: { path: string; content: string }[] }, title: string, body: string): Promise<string> {
  const token = app.config.githubToken;
  const call = (m: string, p: string, b?: unknown) => api(app, token, m, `/repos/${fix.repo}${p}`, b);
  const head = await call("GET", `/git/ref/heads/${fix.base}`);
  if (head.object.sha !== fix.sha) throw new Error("the branch moved while testing; run it again");
  const parent = await call("GET", `/git/commits/${fix.sha}`);
  const tree = await call("POST", "/git/trees", { base_tree: parent.tree.sha, tree: fix.files.map((f) => ({ path: f.path, mode: "100644", type: "blob", content: f.content })) });
  const commit = await call("POST", "/git/commits", { message: title, tree: tree.sha, parents: [fix.sha] });
  const branch = `breezy/self-fix-${commit.sha.slice(0, 8)}`;
  await call("POST", "/git/refs", { ref: `refs/heads/${branch}`, sha: commit.sha });
  const pr = await call("POST", "/pulls", { title, body, head: branch, base: fix.base });
  return pr.html_url;
}

export const selfTools: Def[] = [
  {
    name: "my_status", group: "self",
    description: "Breezy's own build, uptime, memory use, budget and VM time.",
    input: z.object({}),
    run: async (_, ctx) => ({
      ...(ctx.turn.isOwner && ctx.app.config.instaboxMachine && ctx.app.config.instaboxKey ? { vm: await vmState(ctx.app) } : {}),
      version: VERSION, runtime: `Mastra on Bun ${Bun.version}`, uptime_minutes: Math.round(process.uptime() / 60), rss_mib: Math.round(process.memoryUsage().rss / 1048576),
      budget: budgetText(ctx.app, ctx.turn.isOwner), ...(ctx.turn.isOwner ? { repo: ctx.app.config.selfRepo, vm_seconds_today: vmSecondsToday(ctx.app), models: { everyday: ctx.app.config.quickModel, complex: ctx.app.config.model, memory: ctx.app.config.memoryModel } } : {}),
    }),
  },
  {
    name: "fix_my_code", group: "self", owner: true, dm: true,
    description: "Fix Breezy's own source: exact edits are tested on the VM (full test suite). If everything passes a PR is opened automatically. Read the files with the github tool first. Never merges or deploys.",
    input: z.object({
      title: z.string().max(100), why: z.string().max(1000),
      edits: z.array(z.object({ path: z.string(), find: z.string().optional().describe("exact text to replace; omit to write the whole file"), replace: z.string() })).min(1).max(8),
    }),
    progress: () => "testing the fix on the VM",
    run: async (a, ctx) => {
      const fix = await prepareFix(ctx.app, a.edits);
      const command = ctx.app.config.testCommand || defaultTest;
      const r = await runInVm(ctx.app, testScript(fix.repo, fix.sha, fix.files, command), { progress: ctx.turn.progress, timeout: 600, tail: 6000 });
      if (r.exit !== 0 || r.timedOut) return { passed: false, log: cut(`${r.stdout}\n${r.stderr}`.slice(-3000), 3000) };
      const body = `${a.why}\n\nOpened by Breezy after \`${command}\` passed on its sandbox. Not merged or deployed.`;
      if (ctx.app.store.get("auto_fix:off")) {
        propose(ctx.app, ctx.turn, "self_pr", { fix, title: a.title, body }, `checks passed. open a PR "${a.title}"?`, "Open PR");
        return { passed: true, waiting: "auto PRs are off; they have an Open PR button" };
      }
      const url = await openPr(ctx.app, fix, a.title, body);
      ctx.app.store.audit(ctx.turn.user, "self_fix_pr", url);
      return { passed: true, pr: url, note: "not merged or deployed" };
    },
  },
];
