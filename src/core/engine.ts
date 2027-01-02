// Takes verified Slack events and turns them into answers.
import {admit,changeJob} from "./work";
import {calculate} from "../tools/compute";
import {learningPaused} from "../memory/facts";
import { runAgent } from "../agent/agent";
import { BudgetError, callContext } from "../budget";
import { channelInfo, isMember } from "./access";
import { parseCommand, runCommand } from "./commands";
import { forgetThread, observe } from "../memory/facts";
import { footerBlocks } from "../slack/footer";
import { attachmentsText } from "../slack/message";
import { deliver, ephemeral, post, progressReporter } from "../slack/reply";
import { cut, mentionsIn, stripMention } from "../slack/text";
import { DAY, id, now } from "../store";
import { ALL_TOOLS } from "../tools/index";
import { setRelay } from "../tools/messaging";
import { tagRequest } from "./tags";
import { VERSION } from "../tools/self";
import { asksBudget, asksCapabilities, budgetText, capabilityAnswer } from "./capabilities";
import { calledByName, gate, isAck, isPause, joinThread, leaveThread, markReplied, threadState, withoutName } from "./gate";
import { gather, otherSpeakers } from "./history";
import { banned, consent, memberName, setConsent } from "./people";
import { conversationKey, replyThread, type App, type Turn } from "./turn";

interface Queue { running: { user: string; controller: AbortController; turn: Turn } | null; waiting: Turn[] }
interface PendingInvite { event: any; body: any; at: number }

export interface Runner { (app: App, turn: Turn, opts: { text: string; context: any[]; where: string; readOnly?:boolean }): Promise<{ text: string; tools: string[]; steps?: number; model?: string }> }

export class Engine {
  private queues = new Map<string, Queue>();
  private paused = new Map<string,{text:string;until:number}>();
  private invites = new Map<string, PendingInvite>();
  constructor(public app: App, private run: Runner = (app, turn, opts) => runAgent(app, turn, opts)) {}

  idle(): boolean { return [...this.queues.values()].every((q) => !q.running && !q.waiting.length); }

  // Abort the requester's running turn in a conversation (stop, or a correction).
  stop(channel: string, user: string, threadTs?: string): boolean {
    let stopped = false;
    for (const [key, q] of this.queues) {
      if (!key.startsWith(`${channel}:`) || (threadTs && !key.endsWith(`:${threadTs}`))) continue;
      if(this.paused.delete(key+":"+user))stopped=true;
      q.waiting = q.waiting.filter((t) => t.user !== user);
      if (q.running?.user === user) { q.running.controller.abort(new Error("stopped")); stopped = true; }
    }
    for(const k of this.paused.keys())if(k.startsWith(channel+":")&&k.endsWith(":"+user)&&(!threadTs||k===channel+":"+threadTs+":"+user)){this.paused.delete(k);stopped=true;}
    const cancelled = this.app.store.run("UPDATE jobs SET status='cancelled', updated=? WHERE user=? AND channel=? AND (?='' OR thread=?) AND status IN ('queued','running','paused','interrupted')",now(),user,channel,threadTs??"",threadTs??"");
    return stopped || cancelled.changes > 0;
  }

  async onEvent(body: any): Promise<void> {
    const event = body.event;
    if (!event || (this.app.config.teamId && body.team_id !== this.app.config.teamId)) return;
    if (body.event_id && !this.app.store.claimEvent(body.event_id)) return;
    switch (event.type) {
      case "message":
      case "app_mention": return this.onMessage(event, body);
      case "member_joined_channel":
        if (event.channel === this.app.config.welcomeChannel && event.user !== this.app.botId) await post(this.app, event.channel, undefined, `welcome <@${event.user}>!`).catch(() => {});
        return;
      case "agent_session_stopped": {
        const user = event.user ?? event.assistant_thread?.user_id;
        const channel = event.channel ?? event.assistant_thread?.channel_id;
        if (user && channel) this.stop(channel, user, event.thread_ts ?? event.assistant_thread?.thread_ts);
        return;
      }
    }
  }

  private async onMessage(event: any, body: any) {
    const app = this.app;
    const subtype = event.subtype;
    if (subtype && !["file_share", "thread_broadcast"].includes(subtype)) return;
    if (event.bot_id || !event.user || event.user === app.botId) return;
    let channelType: Turn["channelType"] = event.channel_type ?? (event.channel?.startsWith("D") ? "im" : "channel");
    const raw = String(event.text ?? "");
    const mentioned = raw.includes(`<@${app.botId}`);
    // Channels send both app_mention and message for a mention: take the first.
    if (!app.store.claimEvent(`msg:${event.channel}:${event.ts}`)) return;

    if (banned(app, event.user)) return;
    if (!event.channel_type && channelType === "channel") {
      const info = await channelInfo(app, event.channel).catch(() => null);
      if (info?.isPrivate) channelType = "group";
    }

    // The two old party tricks.
    if (raw.includes(":ultrafastparrot:") && channelType !== "im") await post(app, event.channel, event.thread_ts, ":ultrafastparrot:").catch(() => {});
    if (/super sus/i.test(raw)) await app.slack.call("reactions.add", { channel: event.channel, timestamp: event.ts, name: "susge" }).catch(() => {});

    const isDM = channelType === "im";
    const isOwner = event.user === app.config.ownerId;
    const text = stripMention(raw, app.botId);
    const local = withoutName(text).toLowerCase().replace(/[.!]+$/, "").trim();
    const base = { channel: event.channel, isDM, threadTs: event.thread_ts === event.ts ? undefined : event.thread_ts, ts: event.ts };
    const key = conversationKey(base);
    const addressed = isDM || mentioned || calledByName(text);
    const state = threadState(app, key);
    const inThread = !!base.threadTs || isDM;
    // A first answer may still be running, with nothing recorded yet.
    if (!addressed && !(inThread && (state?.last_bot || this.queues.has(key) || this.paused.has(key+":"+event.user)))) return;
    if (app.config.optInChannel && !isOwner && !(await isMember(app, app.config.optInChannel, event.user).catch(() => false))) return;

    if (app.store.get("paused") && !isOwner) return;
    if (app.config.aiChannel && !isOwner && !isDM && event.channel !== app.config.aiChannel) return;

    const thread = replyThread(base);
    const say = (t: string) => post(app, event.channel, thread, t);
    const privately = (t: string) => (isDM ? say(t) : ephemeral(app, event.channel, event.user, thread, t));

    // Opt in/out works before consent.
    if (addressed && /^opt[ -]?out$/.test(local)) { setConsent(app, event.user, false); this.stop(event.channel, event.user); await privately("done. i'll stay quiet around you and forgot what i remembered. say \"opt in\" to come back."); return; }
    if (addressed && /^opt[ -]?in$/.test(local)) { setConsent(app, event.user, true); await privately("you're in."); return; }
    const status = consent(app, event.user);
    if (status === "denied") return;
    if (status !== "allowed") {
      if (addressed) await this.invite(event, body, thread);
      return;
    }

    // Local controls: free, instant, no model.
    const control=/^(pause|resume|steer)(?: (?:the |my )?(?:background )?(?:job|research))?(?: ([a-f0-9]{8}))?(?:[:,] (.+))?$/i.exec(withoutName(text).trim());
    const pauseKey=key+":"+event.user;
    const current=this.queues.get(key)?.running;
    if(control && inThread && !control[2] && /^(pause|resume)$/i.test(local)){
      for(const [k,p] of this.paused)if(p.until<now())this.paused.delete(k);
      if(local==="pause" && current && current.user===event.user && !current.turn.files.length){
        if(this.paused.size>=50)this.paused.delete(this.paused.keys().next().value!);
        this.paused.set(pauseKey,{text:current.turn.text,until:now()+15*60000});
        current.controller.abort(new Error("paused"));
        await say("paused. say resume within 15 min to continue the research.");return;
      }
    }
    if(control && inThread && !(local==="resume" && this.paused.has(pauseKey))){
      const note=changeJob(app,event.user,event.channel,thread,control[1]!.toLowerCase(),control[2],control[3]);
      if(note){await say(note);return;}
    }
    if (/^(!?stop|stop it|cancel)$/.test(local)) {
      const stopped = this.stop(event.channel, event.user, thread);
      if (stopped) await app.slack.call("reactions.add", { channel: event.channel, timestamp: event.ts, name: "octagonal_sign" }).catch(() => {});
      else if (addressed) await say("nothing of yours is running here.");
      return;
    }
    if (/^(!leave|leave( this thread)?|please leave( this thread)?)$/.test(local)) { leaveThread(app, key); await say("ight, i'm out. tag me if u want me back."); return; }
    if (/^(!join|join( this thread)?)$/.test(local)) { joinThread(app, key); await say("back."); return; }
    if (addressed && /^(!forget|forget this thread)$/.test(local)) { this.paused.delete(pauseKey); forgetThread(app, event.user, event.channel, thread ?? event.ts); app.store.del(`seen:${key}`); app.store.del("math:"+key); await privately("forgot what i kept from this thread."); return; }
    if (addressed && /^stop relay dms?$/.test(local)) { setRelay(app, event.user, false); await privately("nobody can DM u through me now."); return; }
    if (addressed && /^allow relay dms?$/.test(local)) { setRelay(app, event.user, true); await privately("DMs through me are back on."); return; }
    if (addressed && asksBudget(text)) { await privately(budgetText(app, isOwner)); markReplied(app, key, event.user, "budget"); return; }

    const turn: Turn = {
      ...base, user: event.user, userName: await memberName(app, event.user), channelType, text, files: event.files ?? [], attached: attachmentsText(event) || undefined,
      actionToken: event.action_token ?? event.assistant_thread?.action_token ?? body.event?.assistant_thread?.action_token,
      isOwner, signal: new AbortController().signal, privateSources: new Set(), groups: new Set(), progress: async () => {}, cards: [], uploads: [],
    };
    const paused=this.paused.get(pauseKey);
    if(paused && local==="resume"){
      this.paused.delete(pauseKey);
      if(paused.until>=now()){
        turn.text="Resume this task with read-only tools. Do not repeat actions. "+paused.text;
        turn.readOnly=true;
        this.enqueue(turn);return;
      }
    }
    const command = parseCommand(withoutName(text));
    if (command) {
      // Personal records are answered privately in channels.
      const result = await runCommand(app, turn, command.name, command.args);
      if (result && "reply" in result) { await privately(result.reply); markReplied(app, key, event.user, result.reply); return; }
      if (result) { turn.text = result.prompt; this.enqueue(turn); }
      return;
    }
    if (addressed && asksCapabilities(text)) {
      const answer = capabilityAnswer(ALL_TOOLS, app, turn);
      await say(answer); markReplied(app, key, event.user, answer); return;
    }

    const verdict = await gate(app, {
      key, text, user: event.user, isDM, inThread: !!base.threadTs, mentioned, hasFiles: !!event.files?.length,
      others: () => otherSpeakers(app, turn, state?.last_bot ?? 0),
    });
    if (verdict === "ignore") return;
    if (verdict === "ack") {
      // A pause or "thanks" aimed at Breezy gets a small nod at most.
      if (mentioned && isPause(text)) await app.slack.call("reactions.add", { channel: event.channel, timestamp: event.ts, name: "ok_hand" }).catch(() => {});
      return;
    }
    if (state?.left_at) joinThread(app, key);
    const tag = await tagRequest(app, turn).catch(() => "i couldn't confirm the tag went through.");
    if (tag !== null) {
      if (tag) await say(tag);
      markReplied(app, key, event.user, tag || "(tagged a member)");
      return;
    }
    const number=calculate(withoutName(text));
    if(number!==null && !event.files?.length && !turn.attached){
      const answer=String(number);
      app.store.put("math:"+key,answer,300000);
      await say(answer); markReplied(app,key,event.user,answer); return;
    }
    const style=/^(?:please |pls )?(?:keep |make |give me |i prefer )(?:your |ur |the )?(short|shorter|brief|detailed|longer|more detailed) (?:replies|answers|responses)(?: from now on)?$/i.exec(local);
    if(style && !learningPaused(app,event.user)){
      app.store.put("style:"+event.user,/short|brief/i.test(style[1]!)?"short":"detailed");
      await privately("got it, i'll remember that.");return;
    }
    if (/^(?:(?:what|which) (?:ai )?model(?:s)? (?:are (?:u|you)(?: using)?|do (?:u|you) use)|why (?:do (?:you|u)|does (?:it|breezy)) (?:always )?use sol)\??$/.test(local)) {
      const answer = `i use ${app.config.quickModel} for everyday questions and ${app.config.model} for harder work like debugging. short replies often skip the model label.`;
      await say(answer);
      markReplied(app, key, event.user, answer);
      return;
    }
    this.enqueue(turn);
  }

  private enqueue(turn: Turn) {
    const key = conversationKey(turn);
    const q = this.queues.get(key) ?? { running: null, waiting: [] };
    this.queues.set(key, q);
    const running = q.running;
    // "actually, use rust instead" while it's still working: restart with both.
    if (running && running.user === turn.user && /^(actually|wait|no+,? |nah|instead|nvm,? )/i.test(turn.text)) {
      turn.readOnly=running.turn.readOnly;
      turn.text = `${running.turn.text}\n(then they added) ${turn.text}`;
      running.controller.abort(new Error("steered"));
    }
    // Several quick messages from one person become one turn.
    const last = q.waiting.at(-1);
    if (last && last.user === turn.user && last.readOnly===turn.readOnly) {
      last.text = `${last.text}\n${turn.text}`;
      last.files = [...last.files, ...turn.files];
      last.attached = [last.attached, turn.attached].filter(Boolean).join("\n") || undefined;
      last.ts = turn.ts;
    } else if (q.waiting.length < 5) q.waiting.push(turn);
    if (!q.running) void this.drain(key, q);
  }

  private async drain(key: string, q: Queue) {
    while (q.waiting.length) {
      const turn = q.waiting.shift()!;
      const controller = new AbortController();
      turn.signal = controller.signal;
      q.running = { user: turn.user, controller, turn };
      try {
        const release=await admit(turn.signal);
        try {await this.answer(key, turn)} finally {release()}
      } catch(e){if(!turn.signal.aborted)console.error("turn failed:",e)}
      q.running = null;
    }
    this.queues.delete(key);
  }

  private async answer(key: string, turn: Turn) {
    const app = this.app;
    const thread = replyThread(turn);
    const progress = progressReporter(app, turn);
    turn.progress = progress.progress;
    const expire = () => this.queues.get(key)?.running?.controller.abort(new Error("timeout"));
    let timeout = setTimeout(expire, 5 * 60_000);
    const log = { id: id(), at: now(), meter: { cost: 0 }, model: "", steps: 0, tools: [] as string[], status: "ok" };
    try {
      turn.trace=(name)=>{log.tools.push(name)};
      void progress.thinking();
      const where = turn.isDM ? "a DM" : `channel <#${turn.channel}>${turn.channelType === "group" ? " (private)" : ""}, ${turn.threadTs ? "in a thread" : "starting a thread"}`;
      const gathered = await gather(app, turn, key);
      if (turn.selfEdit) {
        clearTimeout(timeout);
        timeout = setTimeout(expire, 12 * 60_000);
      }
      const context=gathered.context;
      const math=app.store.get<string>("math:"+key);
      const input=math && /\b(that|it|previous|result|times|multiply|divide|add|subtract)\b/i.test(turn.text)?"Previous local calculation returned "+math+".\n"+gathered.text:gathered.text;
      app.store.del("math:"+key);
      const result = await callContext.run({ user: turn.user, feature: turn.isOwner ? "owner" : "chat", signal: turn.signal, meter: Object.assign(log.meter,{turn:log.id}) }, () => this.run(app, turn, { text: input, context, where, readOnly:turn.readOnly }));
      turn.signal.throwIfAborted();
      Object.assign(log, { model: result.model ?? "", steps: result.steps ?? 0, tools: result.tools });
      let text = result.tools.includes("skip") ? "" : result.text;
      const quiet = result.tools.includes("react") || result.tools.includes("skip");
      if (!text && !turn.cards.length && !turn.uploads.length && !quiet) text = "hmm, i got nothing. say that again?";
      // Rate buttons only where there was real work; short banter stays clean.
      const footer = text && (result.tools.length > 0 || text.length > 500) && !app.store.get("footer:off") ? footerBlocks(log.id, now() - log.at, result.model ?? "") : [];
      if (await deliver(app, turn, text, progress, footer)) {
        markReplied(app, key, turn.user, text || "(reacted)");
        observe(app, turn, key);
      }
    } catch (error) {
      const reason = turn.signal.aborted ? String((turn.signal.reason as Error)?.message) : "";
      log.status = reason || (error instanceof BudgetError ? "budget" : "error");
      await progress.finish(null, "error");
      if (reason === "paused" || reason === "stopped" || reason === "steered") return;
      if (error instanceof BudgetError || (error as any)?.cause instanceof BudgetError) { await post(app, turn.channel, thread, (error as Error).message); return; }
      console.error("answer failed:", (error as Error).message);
      app.store.audit(turn.user, "turn_error", (error as Error).message);
      await post(app, turn.channel, thread, reason === "timeout" ? "that took too long, i stopped. ask again or give me a smaller piece." : "something broke on my end, try again in a sec.").catch(() => {});
    } finally {
      clearTimeout(timeout);
      app.store.run("INSERT OR IGNORE INTO turns(id, at, user, channel, kind, model, steps, tools, ms, cost, status) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        log.id, log.at, turn.user, turn.channel, turn.channelType, log.model, log.steps, JSON.stringify(log.tools), now() - log.at, log.meter.cost, log.status);
    }
  }

  // ---- first-use consent ----
  private async invite(event: any, body: any, thread: string | undefined) {
    const nonce = crypto.randomUUID();
    const t = now();
    for (const [k, v] of this.invites) if (t - v.at > 10 * 60_000 || v.event.user === event.user) this.invites.delete(k);
    this.invites.set(nonce, { event, body, at: t });
    const hint = "first time here: i send your messages to OpenAI to answer, and remember useful stuff so i don't ask twice. ok?";
    const button = (action_id: string, label: string, style?: string) => ({ type: "button", action_id, value: nonce, ...(style ? { style } : {}), text: { type: "plain_text", text: label } });
    const blocks = [{ type: "section", text: { type: "plain_text", text: hint } }, { type: "actions", elements: [button("breezy_allow", "Agree and continue", "primary"), button("breezy_deny", "No thanks")] }];
    if (event.channel_type === "im") await this.app.slack.call("chat.postMessage", { channel: event.channel, thread_ts: event.thread_ts, text: hint, blocks });
    // Only in the open thread; a top-level prompt goes in the channel itself.
    else await this.app.slack.call("chat.postEphemeral", { channel: event.channel, user: event.user, thread_ts: event.thread_ts, text: hint, blocks });
    void thread;
  }

  async answerInvite(nonce: string, user: string, allow: boolean): Promise<string> {
    const pending = this.invites.get(nonce);
    if (pending && pending.event.user !== user) return "that prompt isn't yours.";
    setConsent(this.app, user, allow);
    this.invites.delete(nonce);
    if (!allow) return "i'll stay quiet. DM me \"opt in\" if u change your mind.";
    if (pending && now() - pending.at < 10 * 60_000) {
      this.app.store.run("DELETE FROM events WHERE id = ?", `msg:${pending.event.channel}:${pending.event.ts}`);
      await this.onMessage(pending.event, pending.body);
      return "you're in.";
    }
    return "you're in. send that again?";
  }
}

export const about = () => `Breezy ${VERSION}`;
