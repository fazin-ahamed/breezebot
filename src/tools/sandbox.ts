// The one Instabox Linux Medium VM: wake it, run a bounded job, pause after 15 idle
// minutes only when Breezy woke this run. Used for repo search, owner commands and self-fix tests.
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { z } from "zod";
import { propose } from "../core/confirm";
import type { App } from "../core/turn";
import { id, now, DAY } from "../store";
import { cut } from "../slack/text";
import runner from "../../assets/process.py" with { type: "text" };
import {looksSecret} from "../memory/facts";
import scanner from "../../assets/repo_scan.py" with { type: "text" };
import { validRepo } from "./github";
import type { Ctx, Def } from "./common";

export type Cli = (op: string, args: string[], timeoutMs: number, input?: string) => Promise<{ data: any; ok: boolean }>;
let cliOverride: Cli | null = null;
export const setCli = (cli: Cli | null) => { cliOverride = cli; };

function cli(app: App): Cli {
  return cliOverride ?? (async (op, args, timeoutMs, input) => {
    const home = join(app.config.dataDir, "instabox-home");
    mkdirSync(home, { recursive: true, mode: 0o700 });
    const proc = Bun.spawn(["instabox", op, app.config.instaboxMachine, "--json", ...args], {
      env: { PATH: process.env.PATH ?? "/usr/bin:/bin", HOME: home, INSTABOX_API_KEY: app.config.instaboxKey, INSTABOX_NO_UPDATE_CHECK: "1" },
      stdin: input === undefined ? "ignore" : new Blob([input]), stdout: "pipe", stderr: "ignore", timeout: timeoutMs,
    });
    const out = await new Response(proc.stdout).text();
    const code = await proc.exited;
    let data: any;
    try { data = JSON.parse(out); } catch { throw new Error("instabox failed; check the key and VM id"); }
    if (data.error || (code !== 0 && op !== "exec")) throw new Error(`instabox ${op} failed (state or cooldown?)`);
    return { data, ok: code === 0 };
  });
}

const DAILY_SECONDS = 1800;
let busy = false;

export function vmSecondsToday(app: App) { return app.store.get<number>(`vm:${Math.floor(now() / DAY)}`) ?? 0; }
const charge = (app: App, s: number) => app.store.put(`vm:${Math.floor(now() / DAY)}`, Math.max(0, vmSecondsToday(app) + s), 2 * DAY);

export const VM_IDLE_MS = 15 * 60_000;
const leaseKey = "vm:idle";
type Lease = { id: string; started: string; due: number };

function sameRun(lease: Lease, m: any) {
  return m.id === lease.id && m.state === "running" && m.runStartedAt === lease.started;
}

// Reuse the scheduler and the job mutex. The timestamp prevents a stale
// timeout from suspending a different run after a restart or manual wake.
export async function pauseIdleVm(app: App, at = now()) {
  const lease = app.store.get<Lease>(leaseKey);
  if (!lease || busy || at < lease.due) return;
  if (lease.id !== app.config.instaboxMachine || !app.config.instaboxKey) return;
  busy = true;
  try {
    const run = cli(app);
    const { data } = await run("get", [], 75_000);
    if (sameRun(lease, data)) {
      const activity = Date.parse(data.lastActivityAt);
      if (Number.isFinite(activity) && activity + VM_IDLE_MS > at) {
        app.store.put(leaseKey, { ...lease, due: activity + VM_IDLE_MS }, DAY);
        return;
      }
      const { data: paused } = await run("pause", [], 75_000);
      if (paused.id !== lease.id || !["paused", "suspended", "stopped"].includes(paused.state))
        throw new Error("VM pause not confirmed");
    }
    app.store.del(leaseKey);
  } catch (error) {
    app.store.put(leaseKey, { ...lease, due: at + 60_000 }, DAY);
    throw error;
  } finally { busy = false; }
}

export interface Result { exit: number; timedOut: boolean; truncated: boolean; stdout: string; stderr: string; idlePause: boolean }

export async function runInVm(app: App, command: string, opts: { progress?: (s: string) => Promise<void>; timeout?: number; tail?: number; signal?: AbortSignal; input?: string } = {}): Promise<Result> {
  if (!/^m_[A-Za-z0-9]+$/.test(app.config.instaboxMachine) || !app.config.instaboxKey) throw new Error("the sandbox isn't configured");
  if (!command.trim() || command.length > 96_000) throw new Error("give a shorter command");
  if (busy) throw new Error("the VM is busy with another job");
  const timeout = Math.min(opts.timeout ?? 80, 590);
  if (vmSecondsToday(app) + timeout > DAILY_SECONDS) throw new Error("today's VM time is used up");
  busy = true;
  const run = cli(app);
  const progress = opts.progress ?? (async () => {});
  let lease: Lease | null = null;
  try {
    const { data: machine } = await run("get", [], 75_000);
    if (machine.id !== app.config.instaboxMachine || machine.template?.id !== "agent-browser" || machine.spec?.vcpus !== 4) throw new Error("that VM isn't the configured Linux Medium one");
    const wake = machine.state === "running" ? null : machine.state === "paused" || machine.state === "suspended" ? "resume" : machine.state === "stopped" ? "start" : undefined;
    if (wake === undefined) throw new Error(`the VM is ${machine.state}`);
    opts.signal?.throwIfAborted();
    if (wake) {
      await progress(wake === "start" ? "starting the instabox VM" : "resuming the instabox VM");
      const { data: ready } = await run(wake, ["--no-vault"], 75_000);
      if (ready.id !== machine.id || ready.state !== "running") throw new Error("the VM didn't start");
      if (typeof ready.runStartedAt === "string" && ready.runStartedAt)
        lease = { id: ready.id, started: ready.runStartedAt, due: 0 };
    } else {
      const prior = app.store.get<Lease>(leaseKey);
      if (prior && sameRun(prior, machine)) lease = prior;
    }
    // Leave a conservative deadline if the process dies mid-command.
    if (lease) app.store.put(leaseKey, { ...lease, due: now() + timeout * 1000 + VM_IDLE_MS }, DAY);
    else app.store.del(leaseKey);
    opts.signal?.throwIfAborted();
    await progress("running in the sandbox");
    const job = id();
    const script = `set -eu
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cat > "$work/job" <<'BREEZY_${job}'
${command}
BREEZY_${job}
exec 3<&0
setsid timeout -k 2 ${timeout} bash "$work/job" <&3 > "$work/out" 2>&1 &
pid=$!
rc=0
wait "$pid" || rc=$?
tail -c ${opts.tail ?? 8000} "$work/out"
exit $rc`;
    charge(app, timeout);
    const started = now();
    try {
      const { data } = await run("exec", ["--timeout", String(timeout + 10), ...(opts.input === undefined ? [] : ["--stdin"]), "--", "bash", "-lc", script], (timeout + 40) * 1000, opts.input);
      return { exit: data.exitCode, timedOut: !!data.timedOut, truncated: !!data.truncated, stdout: String(data.stdout ?? ""), stderr: String(data.stderr ?? ""), idlePause: !!lease };
    } finally {
      charge(app, Math.min(timeout, Math.ceil((now() - started) / 1000)) - timeout);
    }
  } finally {
    // No await between releasing the lock and renewing the durable lease.
    busy = false;
    if (lease) app.store.put(leaseKey, { ...lease, due: now() + VM_IDLE_MS }, DAY);
  }
}

export async function scanRepo(app: App, repo: string, revision: string, terms: string[], offset: number, progress?: (s: string) => Promise<void>) {
  if (!validRepo(repo)) throw new Error("give a repo as owner/name");
  const payload = Buffer.from(JSON.stringify([repo, revision, terms, offset])).toString("base64");
  // Only this fixed reader runs. The payload is data, never shell syntax.
  const r = await runInVm(app, `exec /usr/bin/python3 -I - ${payload} <<'BREEZY_SCAN'\n${scanner}\nBREEZY_SCAN`, { progress, tail: 24_000 });
  if (r.exit !== 0 || r.timedOut || r.truncated) throw new Error("the repository reader failed");
  const data = JSON.parse(r.stdout);
  if (!/^[a-f0-9]{40}$/.test(data.revision)) throw new Error("unexpected revision");
  return data;
}

async function runCommand(app: App, command: string, progress: (s: string) => Promise<void>): Promise<string> {
  const r = await runInVm(app, command, { progress });
  return `exit ${r.exit}${r.timedOut ? " (timed out)" : ""}${r.idlePause ? ", VM pauses after 15 idle minutes" : ""}\n${cut(`${r.stdout}\n${r.stderr}`.trim().slice(-2500), 2500)}`;
}
export const executeCommand = (app: App, command: string) => runCommand(app, command, async () => {});

export async function vmState(app: App): Promise<string> {
  try { return String((await cli(app)("get", [], 15_000)).data.state ?? "unknown"); } catch { return "unreachable"; }
}

// Each conversation gets its own scratch folder on the VM.
export const workFolder = (turn: { channel: string; threadTs?: string; ts: string; isDM: boolean }) =>
  `breezy-work/${`${turn.channel}-${turn.threadTs ?? (turn.isDM ? "dm" : turn.ts)}`.replace(/[^A-Za-z0-9-]/g, "_")}`;
const safeName = (p: string) => p.length > 0 && p.length <= 200 && !p.startsWith("/") && !p.startsWith("-") && !p.split("/").includes("..") && /^[\w./ -]+$/.test(p);
const quote = (s: string) => `'${s.replaceAll("'", "'\\''")}'`;

export function fileScript(folder: string, a: { op: string; path?: string; content?: string; find?: string; replace?: string }): string {
  const head = `set -eu\nmkdir -p "$HOME"/${quote(folder)}\ncd "$HOME"/${quote(folder)}`;
  if (a.op === "list") return `${head}\nfind . -type f -printf '%s %P\\n' | head -200`;
  if (!a.path || !safeName(a.path)) throw new Error("give a relative file path");
  const p = quote(`./${a.path}`);
  if (a.op === "read") return `${head}\nhead -c 20000 -- ${p}`;
  if (a.op === "delete") return `${head}\nrm -- ${p}`;
  if (a.op === "write") return `${head}\nmkdir -p "$(dirname -- ${p})"\nprintf %s ${Buffer.from(a.content ?? "").toString("base64")} | base64 -d > ${p}\nwc -c -- ${p}`;
  if (!a.find) throw new Error("give the text to replace");
  const py = "import sys,base64,pathlib\np=pathlib.Path(sys.argv[1]); t=p.read_text(); a,b=(base64.b64decode(x).decode() for x in sys.argv[2:4])\nassert t.count(a)==1, 'the text must appear exactly once'\np.write_text(t.replace(a,b)); print('edited')";
  return `${head}\npython3 -I -c ${quote(py)} ${p} ${Buffer.from(a.find).toString("base64")} '${Buffer.from(a.replace ?? "").toString("base64")}'`;
}

type Handle={folder:string;id:string;until:number;started:number};
const processKey="vm:process";
export async function processAction(app:App,folder:string,op:string,command?:string,signal?:AbortSignal,progress?:(s:string)=>Promise<void>){
 if(!/^breezy-work\/[\w-]+$/.test(folder))throw Error("invalid workspace");
 const active=app.store.get<Handle>(processKey);
 const key="vm:last:"+folder;
 const previous=app.store.get<Handle>(key);
 if(op==="start"&&active&&active.until>now())throw Error("one command is already running. check its status first");
 if(op!=="start"&&!previous)throw Error("no process in this workspace");
 const handle=op==="start"?{id:id(),folder,until:now()+400000,started:now()}:previous!;
 if(op==="start"){
   if(busy || vmSecondsToday(app)+325>DAILY_SECONDS)throw Error("sandbox busy or near daily limit");
   // Reserve the worst case before launching. A lost response must not replay the command.
   charge(app,300);app.store.put(processKey,handle,DAY);app.store.put(key,handle,DAY);
 }
 const payload=Buffer.from(JSON.stringify({...handle,op,command})).toString("base64");
 const r=await runInVm(app,`/usr/bin/python3 -I - ${payload} <<'BREEZY_PROCESS'\n${runner}\nBREEZY_PROCESS`,{timeout:18,tail:24000,signal,progress});
 if(r.exit!==0||r.truncated)throw Error("process status unavailable. check status before retrying");
 const result=JSON.parse(r.stdout);
 if(result.id!==handle.id)throw Error("wrong process response");
 if(!result.running && app.store.get<Handle>(processKey)?.id===handle.id){
   app.store.del(processKey);
   if(op==="start")charge(app,-300);
   else if(result.exit!=null && Math.floor(handle.started/DAY)===Math.floor(now()/DAY))charge(app,Math.min(0,Math.ceil((now()-handle.started)/1000)-300));
 }else if(result.running){
   const lease=app.store.get<Lease>(leaseKey);
   if(lease)app.store.put(leaseKey,{...lease,due:Math.max(lease.due,handle.until+VM_IDLE_MS)},DAY);
 }
 if(looksSecret(result.output))result.output="[sensitive output omitted]";
 return result;
}

export const sandboxTools: Def[] = [
 {
  name:"vm_process",group:"sandbox",owner:true,dm:true,needs:c=>!!(c.instaboxKey&&c.instaboxMachine),
  description:"Tail the last command in this DM workspace, or stop it when requested. Long commands keep running up to 5 minutes.",
  input:z.object({op:z.enum(["status","stop"])}),
  run:async(a,ctx)=>{
   if(a.op==="stop"&&!/\b(stop|kill|cancel|terminate)\b/i.test(ctx.turn.text))throw Error("ask to stop the command first");
   return processAction(ctx.app,workFolder(ctx.turn),a.op,undefined,ctx.turn.signal,ctx.turn.progress)
  }
 },
  {
    name: "workspace", group: "sandbox", owner: true, dm: true,
    description: "Files in this conversation's scratch folder on the VM: list, read, write, edit (exact replace), delete or attach an artifact (640KB). run_command runs inside it.",
    input: z.object({ op: z.enum(["list", "read", "write", "edit", "delete","artifact"]), path: z.string().optional(), content: z.string().max(60_000).optional(), find: z.string().optional(), replace: z.string().optional() }),
    needs: (c) => !!(c.instaboxKey && c.instaboxMachine),
    progress: (a) => `${a.op} ${a.path ?? "files"}`,
    run: async (a, ctx) => {
      if(a.op==="artifact"){
       if(!a.path || !safeName(a.path) || !/\.(txt|log|md|json|csv|pdf|png|jpg|webp|gif|svg|ts|js|rs|py)$/i.test(a.path) || /(credential|secret|token|password|key\.|\.env)/i.test(a.path) || ctx.turn.uploads.length>=3) throw Error("choose a non-sensitive output file");
       const payload=Buffer.from(JSON.stringify({folder:workFolder(ctx.turn),op:a.op,path:a.path})).toString("base64");
       const r=await runInVm(ctx.app,`/usr/bin/python3 -I - ${payload} <<'BREEZY_PROCESS'\n${runner}\nBREEZY_PROCESS`,{signal:ctx.turn.signal,tail:900000});
       if(r.exit!==0||r.truncated)throw Error("couldn't read the artifact");
       const data=Buffer.from(JSON.parse(r.stdout).data,"base64");
       if(!data.length||data.length>640000||looksSecret(data.toString("utf8")))throw Error("invalid or sensitive artifact");
       ctx.turn.uploads.push({name:a.path.split("/").at(-1),data});
       return {attached:a.path,bytes:data.length};
      }
      const r = await runInVm(ctx.app, fileScript(workFolder(ctx.turn), a), { progress: ctx.turn.progress, tail: 20_000 });
      return r.exit === 0 ? r.stdout || "done" : { error: cut(r.stdout || r.stderr, 1000) };
    },
  },
  {
    name: "search_repo_clone", group: "sandbox", owner: true,
    description: "Clone a public repo on the VM and search all its files for up to 8 literal terms. Returns line hits with context and the pinned revision; pass it back as revision for follow-ups.",
    input: z.object({ repo: z.string(), terms: z.array(z.string().min(2)).min(1).max(8), revision: z.string().optional(), offset: z.number().int().min(0).max(4096).optional() }),
    needs: (c) => !!(c.instaboxKey && c.instaboxMachine),
    progress: (a) => `searching a clone of ${a.repo}`,
    run: async (a, ctx) => {
      const v = await scanRepo(ctx.app, a.repo, a.revision ?? "", a.terms, a.offset ?? 0, ctx.turn.progress);
      const line = (r: any[]) => `${r[0]}:${r[1]} ${cut(r[2], 240)}`;
      return { revision: v.revision, searched_files: v.searched, matches: v.matches, hits: v.rows.map(line), context: v.context.map(line), best_paths: v.paths.slice(0, 20), link_base: `https://github.com/${a.repo}/blob/${v.revision}/` };
    },
  },
  {
    name: "run_command", group: "sandbox", owner: true, dm: true,
    description: "Run a shell command on the owner's VM. After 6 seconds use vm_process for status. Runs directly only if the owner typed that exact command; otherwise they get a Run button.",
    input: z.object({ command: z.string().min(1).max(4000) }),
    needs: (c) => !!(c.instaboxKey && c.instaboxMachine),
    run: async (a, ctx: Ctx) => {
      // A command invented from page or repo text never runs unseen.
      const folder=workFolder(ctx.turn);
      if(a.command.length>2500)throw Error("use a workspace script so the full command fits the confirmation");
      if (ctx.turn.text.includes(`\`${a.command}\``)) return processAction(ctx.app,folder,"start",a.command,ctx.turn.signal,ctx.turn.progress);
      propose(ctx.app, ctx.turn, "command", { command: a.command, folder }, `run this on the VM?\n\`\`\`${a.command}\`\`\``, "Run");
      return { waiting: "they have a Run button" };
    },
  },
];
