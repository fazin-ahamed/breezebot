// HTTP: signed Slack events, buttons and the slash command, plus the dashboard.
import { handleAdmin, newAdminCode } from "../admin/api";
import { capabilityAnswer } from "../core/capabilities";
import { resolveConfirmation } from "../core/confirm";
import { banned, consent, setConsent } from "../core/people";
import { helpText, parseCommand, runCommand } from "../core/commands";
import type { Engine } from "../core/engine";
import type { App, Turn } from "../core/turn";
import { forgetFact } from "../memory/facts";
import { addServer, removeServer } from "../tools/mcp";
import { setSchedule } from "../tools/schedule";
import { ALL_TOOLS } from "../tools/index";
import { startDeviceFlow } from "../tools/github";
import { homeView } from "./home";
import { post } from "./reply";
import { verifySlack } from "./verify";

const json = (data: unknown, status = 200) => new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = () => new Response("", { status: 200 });

export function handler(app: App, engine: Engine) {
  const background = (work: Promise<unknown>) => void work.catch((e) => console.error("background:", e.message));

  async function publishHome(user: string) {
    await app.slack.call("views.publish", { user_id: user, view: await homeView(app, user) });
  }

  async function respond(url: string, body: object) {
    const u = new URL(url);
    if (u.protocol !== "https:" || u.hostname !== "hooks.slack.com") return;
    await app.fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body), signal: AbortSignal.timeout(10_000) });
  }

  async function action(payload: any) {
    const a = payload.actions?.[0];
    const user = payload.user?.id;
    if (!a || !user || (app.config.teamId && payload.team?.id !== app.config.teamId)) return;
    const done = (text: string) => payload.response_url ? respond(payload.response_url, { replace_original: true, text, blocks: [] }) : Promise.resolve();
    switch (a.action_id) {
      case "breezy_allow":
      case "breezy_deny": return done(await engine.answerInvite(a.value, user, a.action_id === "breezy_allow"));
      case "breezy_confirm":
      case "breezy_cancel": {
        const row = app.store.one<{ user: string }>("SELECT user FROM confirmations WHERE id = ?", a.value);
        // A stranger's click must not replace the owner's card.
        if (row && row.user !== user) return payload.response_url ? respond(payload.response_url, { replace_original: false, response_type: "ephemeral", text: "only the person who asked can press that." }) : undefined;
        return done(await resolveConfirmation(app, a.value, user, a.action_id === "breezy_confirm"));
      }
      case "breezy_rate": {
        const [vote = "", turn = ""] = String(a.value ?? "").split(":");
        if (!/^(up|down)$/.test(vote) || !app.store.one("SELECT 1 FROM turns WHERE id = ?", turn)) return;
        app.store.run("INSERT OR REPLACE INTO ratings(turn, user, vote, at) VALUES(?, ?, ?, ?)", turn, user, vote, Date.now());
        if (!payload.channel?.id) return;
        await app.slack.call("chat.postEphemeral", { channel: payload.channel.id, user, thread_ts: payload.message?.thread_ts, text: vote === "up" ? "ty, noted" : "noted. tell me what was off and i'll remember it." }).catch(() => {});
        return;
      }
      case "breezy_style": {
        const value = a.selected_option?.value;
        if (value === "default") app.store.del(`style:${user}`); else if (value === "short" || value === "detailed") app.store.put(`style:${user}`, value);
        break;
      }
      case "breezy_schedule": {
        const [op, sid = ""] = String(a.selected_option?.value ?? "").split(":");
        if (op === "pause" || op === "resume" || op === "delete") setSchedule(app, user, sid, op);
        break;
      }
      case "breezy_mcp_remove": removeServer(app, user, a.value); break;
      case "breezy_mcp_add": {
        if (consent(app, user) !== "allowed" || !payload.trigger_id) break;
        const field = (block: string, label: string, placeholder: string, optional = false) => ({ type: "input", block_id: block, optional, label: { type: "plain_text", text: label }, element: { type: "plain_text_input", action_id: "v", placeholder: { type: "plain_text", text: placeholder } } });
        await app.slack.call("views.open", { trigger_id: payload.trigger_id, view: { type: "modal", callback_id: "breezy_mcp", title: { type: "plain_text", text: "Add an MCP server" }, submit: { type: "plain_text", text: "Connect" }, blocks: [
          field("name", "Name", "linear"), field("url", "Server URL (https)", "https://mcp.example.com/mcp"), field("token", "Access token", "sent only to that server, stored encrypted", true)] } });
        return;
      }
      case "breezy_home_optin": setConsent(app, user, true); break;
      case "breezy_home_optout": setConsent(app, user, false); break;
      case "breezy_forget": forgetFact(app, { user, isOwner: user === app.config.ownerId } as Turn, a.value); break;
      case "breezy_learning": { const k = `learning:off:${user}`; if (app.store.get(k)) app.store.del(k); else app.store.put(k, true); break; }
      case "breezy_unschedule": app.store.run("UPDATE schedules SET status = 'done' WHERE id = ? AND user = ?", a.value, user); break;
      case "breezy_github_off": app.store.del(`github:${user}`); app.store.audit(user, "github_disconnected"); break;
      case "breezy_github_on": {
        if (consent(app, user) !== "allowed") break;
        const dm = (await app.slack.call("conversations.open", { users: user })).channel.id;
        try { await post(app, dm, undefined, await startDeviceFlow(app, user, async (t) => { await post(app, dm, undefined, t); await publishHome(user); })); }
        catch (e) { await post(app, dm, undefined, (e as Error).message); }
        return;
      }
      default: return;
    }
    await publishHome(user);
  }

  async function submit(payload: any) {
    const user = payload.user?.id;
    if (!user || payload.view?.callback_id !== "breezy_mcp" || consent(app, user) !== "allowed") return;
    const v = (k: string) => String(payload.view.state?.values?.[k]?.v?.value ?? "").trim();
    let text: string;
    try { text = `connected ${v("name")}: ${await addServer(app, user, v("name"), v("url"), v("token"))} tools.`; }
    catch (error) { text = `couldn't connect ${v("name")}: ${(error as Error).message}`; }
    const dm = (await app.slack.call("conversations.open", { users: user })).channel.id;
    await post(app, dm, undefined, text);
    await publishHome(user);
  }

  async function command(form: URLSearchParams) {
    const user = form.get("user_id") ?? "";
    const text = (form.get("text") ?? "").trim().toLowerCase();
    if (app.config.teamId && form.get("team_id") !== app.config.teamId) return json({ response_type: "ephemeral", text: "wrong workspace" });
    if (text === "admin") {
      if (user !== app.config.ownerId) return json({ response_type: "ephemeral", text: "owner only." });
      return json({ response_type: "ephemeral", text: `your code: \`${newAdminCode(app)}\`\nenter it at ${app.config.origin}/admin within 2 minutes. don't share it.` });
    }
    const channel = form.get("channel_id") ?? "";
    const isDM = channel.startsWith("D");
    const turn = { user, isOwner: user === app.config.ownerId, isDM, channel, channelType: isDM ? "im" : "channel", ts: `${Date.now() / 1000}`, text: "" } as unknown as Turn;
    const [word = "", ...rest] = (form.get("text") ?? "").trim().split(/\s+/);
    if (!word) return json({ response_type: "ephemeral", text: capabilityAnswer(ALL_TOOLS, app, turn) });
    const parsed = parseCommand(`!${word} ${rest.join(" ")}`);
    if (!parsed) return json({ response_type: "ephemeral", text: helpText(turn.isOwner) });
    if (banned(app, user) || consent(app, user) !== "allowed" && !["optin", "optout", "help"].includes(parsed.name)) return json({ response_type: "ephemeral", text: "DM me \"opt in\" first." });
    const result = await runCommand(app, turn, parsed.name, parsed.args);
    return json({ response_type: "ephemeral", text: result && "reply" in result ? result.reply : `that one needs a conversation: type \`!${parsed.name} ...\` to me as a message.` });
  }

  return async function fetch(req: Request): Promise<Response> {
    const url = new URL(req.url);
    if (req.method === "GET" && url.pathname === "/healthz") return new Response("ok");
    if (url.pathname === "/admin" || url.pathname.startsWith("/admin/")) return handleAdmin(app, req, url);
    if (req.method !== "POST" || url.pathname !== "/slack/events") return new Response("not found", { status: 404 });

    const raw = await req.text();
    if (!verifySlack(app.config.signingSecret, req.headers.get("x-slack-request-timestamp"), req.headers.get("x-slack-signature"), raw)) return new Response("bad signature", { status: 401 });

    if ((req.headers.get("content-type") ?? "").includes("application/x-www-form-urlencoded")) {
      const form = new URLSearchParams(raw);
      if (form.has("payload")) {
        let payload: any;
        try { payload = JSON.parse(form.get("payload")!); } catch { return new Response("bad payload", { status: 400 }); }
        if (payload.type === "block_actions") background(action(payload));
        if (payload.type === "view_submission") background(submit(payload));
        return ok();
      }
      return command(form);
    }

    let body: any;
    try { body = JSON.parse(raw); } catch { return new Response("bad json", { status: 400 }); }
    if (body.type === "url_verification") return json({ challenge: body.challenge });
    if (body.type === "event_callback") {
      const e = body.event;
      if (e?.type === "app_home_opened" && e.tab === "home") background(publishHome(e.user));
      else background(engine.onEvent(body));
    }
    return ok();
  };
}
