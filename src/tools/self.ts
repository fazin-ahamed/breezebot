// Knowing itself, and fixing itself: self-fixes are tested on the sandbox VM and
// opened as a PR only when every check passes. A separate service rechecks
// eligible changes before merging and deploying the tested tree.
import { automatedPaths, releaseState, queueRelease, localSource } from "../core/releases";
import { looksSecret } from "../memory/facts";
import { z } from "zod";
import { budgetText } from "../core/capabilities";
import { propose } from "../core/confirm";
import type { App } from "../core/turn";
import { cut } from "../slack/text";
import { api, safePath } from "./github";
import { runInVm, vmSecondsToday, vmState } from "./sandbox";
import type { Def } from "./common";

export const VERSION = "0.6.0-mastra";

interface Edit {
  path: string;
  find?: string;
  replace: string;
}

// Apply edits to file contents; each "find" must match exactly once.
export function applyEdit(current: string | null, e: Edit): string {
  if (e.find === undefined) return e.replace;
  if (current === null) throw new Error(`${e.path} doesn't exist`);
  const first = current.indexOf(e.find);
  if (first < 0 || current.indexOf(e.find, first + 1) >= 0)
    throw new Error(`the text to replace in ${e.path} must appear exactly once`);
  return current.slice(0, first) + e.replace + current.slice(first + e.find.length);
}

// The safety checks, and this list, can only be changed by hand.
export const protectedPath = (p: string) =>
  !/^src\/(auto|memory|tools|agent|slack|admin)\/[a-z][a-z0-9_.-]*\.(ts|json|css|js|html)$/.test(p) ||
  /\/(api|self|models|agent|common|index|control|github|mcp|email|messaging|sandbox|worker|schedule|server|client|verify|admin)\.ts$/.test(
    p,
  );
const validRef = (s: string) => /^[a-f0-9]{40}$/.test(s);

export async function prepareFix(app: App, edits: Edit[]) {
  const repo = app.config.selfRepo;
  const token = process.env.BREEZY_RELEASE_TOKEN || app.config.githubToken;
  if (!token) throw new Error("no GitHub token configured for my repo");
  const info = await api(app, token, "GET", `/repos/${repo}`);
  const head = await api(app, token, "GET", `/repos/${repo}/git/ref/heads/${info.default_branch}`);
  const sha = head.object.sha as string;
  if (!validRef(sha) || repo !== "fazin-ahamed/breezebot" || info.default_branch !== "main")
    throw Error("unexpected release target");
  const files: { path: string; content: string }[] = [];
  for (const e of edits) {
    if (!safePath(e.path) || protectedPath(e.path))
      throw new Error(`${e.path} is a protected file; the owner has to change it by hand`);
    let current = files.find((f) => f.path === e.path)?.content ?? localSource(e.path, sha);
    if (current === null) {
      try {
        const f = await api(app, token, "GET", `/repos/${repo}/contents/${e.path}?ref=${sha}`);
        current = Buffer.from(f.content, "base64").toString("utf8");
      } catch {
        throw Error("could not verify the original source file");
      }
    }
    const next = applyEdit(current, e);
    if (next === current || looksSecret(next)) throw Error("empty or sensitive change");
    const existing = files.find((f) => f.path === e.path);
    if (existing) existing.content = next;
    else files.push({ path: e.path, content: next });
  }
  return { repo, sha, base: info.default_branch as string, files };
}

export function testScript(repo: string, sha: string, files: { path: string; content: string }[], command: string): string {
  const writes = files
    .map(
      (f) =>
        `mkdir -p "$(dirname '${f.path.replaceAll("'", "")}')" && printf %s ${Buffer.from(f.content).toString("base64")} | base64 -d > '${f.path.replaceAll("'", "")}'`,
    )
    .join("\n");
  if (repo !== "fazin-ahamed/breezebot" || !validRef(sha) || files.some((f) => protectedPath(f.path)))
    throw Error("invalid test target");
  return `set -euo pipefail
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
chmod 755 "$root"
install -m755 "$(command -v bun)" "$root/bun"
sudo -n -u breezy-worker env -i PATH="$root:/usr/local/bin:/usr/bin:/bin" BUN_JSC_useJIT=false MASTRA_TELEMETRY_DISABLED=1 bash -se <<'BREEZY_ISOLATED_TEST'
set -euo pipefail
d=$(mktemp -d)
export HOME="$d"
trap 'rm -rf "$d"' EXIT
git clone -q https://github.com/${repo}.git "$d/repo"
cd "$d/repo"
git checkout -q --detach ${sha}
test "$(git rev-parse HEAD)" = "${sha}"
bun --no-env-file install --frozen-lockfile --ignore-scripts
base=$(bun --no-env-file --smol scripts/quality.ts | tail -1)
${writes}
git add -u src
git diff --cached --check
tree=$(git write-tree)
test "$tree" != "$(git rev-parse HEAD^{tree})"
${defaultTest}
${command && command !== defaultTest ? command : ""}
candidate=$(bun --no-env-file --smol scripts/quality.ts | tail -1)
python3 - "$base" "$candidate" <<'CHECK'
import json,sys
a,b=map(json.loads,sys.argv[1:])
if b["bytes"]>a["bytes"]*1.05 or b["rss"]>a["rss"]*1.20 or b["ms"]>max(3000,2*a["ms"]):raise SystemExit("performance regression")
print("Request bytes %d to %d, peak KiB %d to %d, replay ms %d to %d"%(a["bytes"],b["bytes"],a["rss"],b["rss"],a["ms"],b["ms"]))
CHECK
printf 'BREEZY_TREE=%s\\n' "$tree"
BREEZY_ISOLATED_TEST`;
}

export const defaultTest =
  "bun --no-env-file --bun run typecheck\nbun --no-env-file test\nbun --no-env-file run build\nbun --no-env-file --smol dist/breezy.js --check-runtime";

export async function openPr(
  app: App,
  fix: { repo: string; sha: string; base: string; testedTree?: string; files: { path: string; content: string }[] },
  title: string,
  body: string,
): Promise<string> {
  if (fix.repo !== "fazin-ahamed/breezebot" || fix.base !== "main" || fix.files.some((f) => protectedPath(f.path)))
    throw Error("unexpected release target");
  const token = process.env.BREEZY_RELEASE_TOKEN || app.config.githubToken;
  const call = (m: string, p: string, b?: unknown) => api(app, token, m, `/repos/${fix.repo}${p}`, b);
  const head = await call("GET", `/git/ref/heads/${fix.base}`);
  if (head.object.sha !== fix.sha) throw new Error("the branch moved while testing; run it again");
  const parent = await call("GET", `/git/commits/${fix.sha}`);
  const tree = await call("POST", "/git/trees", {
    base_tree: parent.tree.sha,
    tree: fix.files.map((f) => ({ path: f.path, mode: "100644", type: "blob", content: f.content })),
  });
  if (!validRef(tree.sha) || tree.sha !== fix.testedTree) throw Error("GitHub tree differs from tested tree");
  const commit = await call("POST", "/git/commits", { message: title, tree: tree.sha, parents: [fix.sha] });
  const branch = `breezy/self-fix-${commit.sha.slice(0, 8)}`;
  await call("POST", "/git/refs", { ref: `refs/heads/${branch}`, sha: commit.sha });
  const pr = await call("POST", "/pulls", { title, body, head: branch, base: fix.base });
  if (fix.files.every((f) => automatedPaths.includes(f.path))) queueRelease(app, fix.sha, commit.sha, tree.sha, pr.number);
  return pr.html_url;
}

export async function checkFix(app: App, edits: Edit[], progress?: (s: string) => Promise<void>, signal?: AbortSignal) {
  const fix = await prepareFix(app, edits);
  const script = testScript(fix.repo, fix.sha, fix.files, app.config.testCommand);
  const r = await runInVm(app, script, { progress, signal, timeout: 580, tail: 6000 });
  const testedTree = /BREEZY_TREE=([a-f0-9]{40})\s*$/.exec(r.stdout)?.[1];
  if (r.exit !== 0 || r.timedOut || !testedTree)
    throw Error("sandbox checks failed: " + cut((r.stdout + r.stderr).slice(-1500), 1500));
  return { ...fix, testedTree, metrics: /Request bytes [\d a-zA-Z,]+/.exec(r.stdout)?.[0] ?? "Replay passed" };
}
export const selfTools: Def[] = [
  {
    name: "read_my_source",
    group: "self",
    owner: true,
    when: (turn) => !turn.readOnly && (turn.isDM || !!turn.selfEdit),
    description:
      "Read my deployed Nest source by relative path. Use before editing. Automatic changes live in src/auto/behavior.json and src/auto/formulas.ts.",
    progress: () => "reading my deployed source",
    input: z.object({ path: z.string().max(120), offset: z.number().int().nonnegative().optional() }),
    run: async (a, ctx) => {
      const state = releaseState();
      const text = state && localSource(a.path, state.live);
      if (!text) return { error: "file unavailable in the deployed checkout. check the source path." };
      const source = text.slice(a.offset ?? 0, (a.offset ?? 0) + 6000);
      if (source) ctx.turn.selfEdit?.read.add(a.path);
      return { revision: state.live, source, editable: !protectedPath(a.path), length: text.length };
    },
  },
  {
    name: "my_status",
    group: "self",
    description: "Breezy's own build, uptime, memory use, budget and VM time.",
    input: z.object({}),
    run: async (_, ctx) => ({
      ...(ctx.turn.isOwner && ctx.app.config.instaboxMachine && ctx.app.config.instaboxKey
        ? { vm: await vmState(ctx.app) }
        : {}),
      version: VERSION,
      runtime: `Mastra on Bun ${Bun.version}`,
      uptime_minutes: Math.round(process.uptime() / 60),
      rss_mib: Math.round(process.memoryUsage().rss / 1048576),
      budget: budgetText(ctx.app, ctx.turn.isOwner),
      ...(ctx.turn.isOwner
        ? {
            repo: ctx.app.config.selfRepo,
            release: releaseState(),
            vm_seconds_today: vmSecondsToday(ctx.app),
            models: {
              everyday: ctx.app.config.quickModel,
              complex: ctx.app.config.model,
              memory: ctx.app.config.memoryModel,
            },
          }
        : {}),
    }),
  },
  {
    name: "fix_my_code",
    group: "self",
    owner: true,
    when: (turn) => !turn.readOnly && (turn.isDM || !!turn.selfEdit),
    description:
      "Fix Breezy's own source: exact edits are tested on the VM (full test suite). Use read_my_source first. In channels, exact replacements need the owner to preview and confirm the public PR after testing. In DMs passing edits can open a PR. The independent Nest controller auto-merges and deploys approved behavior.json and formulas.ts changes. Other source PRs need owner review.",
    input: z.object({
      title: z.string().max(100),
      why: z.string().max(1000),
      edits: z
        .array(
          z.object({
            path: z.string(),
            find: z.string().optional().describe("exact text to replace; omit to write the whole file"),
            replace: z.string(),
          }),
        )
        .min(1)
        .max(8),
    }),
    progress: () => "testing the fix on the VM",
    run: async (a, ctx) => {
      if (looksSecret(a.title + " " + a.why)) throw Error("remove secrets before publishing");
      const { turn } = ctx;
      const edit = turn.selfEdit;
      if (!turn.isOwner || turn.user !== ctx.app.config.ownerId || turn.readOnly || (!turn.isDM && !edit))
        return { error: "only the owner can request a self-edit" };
      if (edit?.testing || edit?.outcome) return { error: "this edit is already being handled" };
      if (edit && a.edits.some((e: Edit) => !edit.read.has(e.path))) return { error: "read each target file first" };
      if (!turn.isDM && a.edits.some((e: Edit) => !e.find)) return { error: "use exact replacements for channel requests" };
      const preview = [a.title, a.why, ...a.edits.map((e: Edit) => `${e.path}\n- ${e.find ?? ""}\n+ ${e.replace}`)].join(
        "\n\n",
      );
      if (!turn.isDM && preview.length > 2600)
        return { error: "split the change into smaller exact edits so the owner can review it" };
      if (edit) edit.testing = true;
      let fix;
      try {
        fix = await checkFix(ctx.app, a.edits, turn.progress, turn.signal);
      } catch (error) {
        turn.signal.throwIfAborted();
        const message = (error as Error).message;
        if (edit && !message.includes("must appear exactly once")) {
          const reason = message.startsWith("sandbox checks failed") ? "sandbox checks failed" : cut(message, 150);
          edit.outcome = "no changes published. " + reason;
        }
        throw error;
      } finally {
        if (edit) edit.testing = false;
      }
      ctx.turn.signal.throwIfAborted();
      const body = `${a.why}\n\nSandbox typecheck, tests, build, runtime and offline replay passed. ${fix.metrics}. Tested tree ${fix.testedTree}.`;
      if (!turn.isDM || ctx.app.store.get("auto_fix:off")) {
        propose(
          ctx.app,
          ctx.turn,
          "self_pr",
          { fix, title: a.title, body },
          `checks passed. open a PR "${a.title}"?`,
          "Open PR",
        );
        if (!turn.isDM) {
          const card = turn.cards.at(-1)!;
          card.text = "Review the tested changes before opening a public PR";
          card.blocks[0] = {
            type: "section",
            text: { type: "plain_text", text: "Open this public PR after passing checks?\n\n" + preview },
          };
        }
        const waiting = "checks passed. review the changes and click Open PR to publish them. nothing’s been pushed yet.";
        if (edit) edit.outcome = waiting;
        return { passed: true, waiting };
      }
      let url;
      try {
        url = await openPr(ctx.app, fix, a.title, body);
      } catch (error) {
        if (edit) edit.outcome = "checks passed, but i couldn't confirm a PR. " + cut((error as Error).message, 150);
        throw error;
      }
      if (edit)
        edit.outcome =
          "checks passed. [opened the PR](" +
          url +
          "). " +
          (ctx.app.store.get("release:request")?.tree === fix.testedTree
            ? "queued for independent release checks."
            : "waiting for review.");
      ctx.app.store.audit(ctx.turn.user, "self_fix_pr", url);
      return {
        passed: true,
        pr: url,
        note:
          ctx.app.store.get("release:request")?.tree === fix.testedTree
            ? "queued for independent release checks"
            : "owner review required",
      };
    },
  },
];
