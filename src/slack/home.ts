// The App Home tab: your memory, reminders, GitHub and consent; budget for the owner.
import { budgetText } from "../core/capabilities";
import { consent } from "../core/people";
import type { App } from "../core/turn";
import type { Fact } from "../memory/facts";
import { serversOf } from "../tools/mcp";
import { catalog } from "../tools/library";
import { account } from "../tools/github";
import { cut } from "./text";

const md = (text: string) => ({ type: "section", text: { type: "mrkdwn", text: cut(text, 3000) } });
const header = (text: string) => ({ type: "header", text: { type: "plain_text", text } });
const button = (action_id: string, label: string, value = "x", style?: string) => ({ type: "button", action_id, value, ...(style ? { style } : {}), text: { type: "plain_text", text: label } });

export async function homeView(app: App, user: string) {
  const owner = user === app.config.ownerId;
  const blocks: any[] = [header("Breezy"), md("DM me or tag me in a channel. I remember what matters and you can see all of it here.")];
  if (consent(app, user) !== "allowed") {
    blocks.push(md("I only read and answer you after you say yes."), { type: "actions", elements: [button("breezy_home_optin", "Agree and start", "x", "primary")] });
    return { type: "home", blocks };
  }
  const style = app.store.get<string>(`style:${user}`) ?? "default";
  const option = (value: string, text: string) => ({ text: { type: "plain_text", text }, value });
  const styles = [option("default", "Like Wind texts"), option("short", "Extra short"), option("detailed", "Detailed")];
  blocks.push({ ...md("*How I reply to you*"), accessory: { type: "static_select", action_id: "breezy_style", options: styles, initial_option: styles.find((o) => o.value === style) ?? styles[0] } });
  const facts = app.store.all<Fact>("SELECT * FROM facts WHERE user = ? AND status = 'active' AND (scope = 'user' OR kind = 'preference') ORDER BY updated DESC LIMIT 12", user);
  const paused = app.store.get(`learning:off:${user}`) === true;
  blocks.push(header("What I remember"));
  if (!facts.length) blocks.push(md("_nothing yet._"));
  for (const f of facts) blocks.push({ ...md(`*${f.kind}* ${f.body}`), accessory: button("breezy_forget", "Forget", f.id) });
  blocks.push({ type: "actions", elements: [button("breezy_learning", paused ? "Resume learning" : "Pause learning")] });

  const schedules = app.store.all<any>("SELECT id, prompt, next, kind, status FROM schedules WHERE user = ? AND status IN ('active','paused') ORDER BY next LIMIT 8", user);
  if (schedules.length) {
    blocks.push(header("Reminders and watches"));
    for (const s of schedules) blocks.push({ ...md(`${cut(s.prompt, 120)}\n_${s.status === "paused" ? "paused" : `<!date^${Math.floor(s.next / 1000)}^{date_short_pretty} {time}|soon>`} · ${s.kind}_`), accessory: { type: "overflow", action_id: "breezy_schedule", options: [option(`${s.status === "paused" ? "resume" : "pause"}:${s.id}`, s.status === "paused" ? "Resume" : "Pause"), option(`delete:${s.id}`, "Delete")] } });
  }

  blocks.push(header("Connections"), md("Your own MCP servers. Only you can use them, and anything that changes things asks you first."));
  for (const s of serversOf(app, user)) blocks.push({ ...md(`*${s.name}* ${JSON.parse(s.tools).length} tools\n${new URL(s.url).host}`), accessory: button("breezy_mcp_remove", "Remove", s.id, "danger") });
  blocks.push({ type: "actions", elements: [button("breezy_mcp_add", "Add a server")] });

  const taught = catalog(app);
  if (taught.length) blocks.push(header("Skills"), md(taught.slice(0, 15).map((k) => `\`${k.name}\` ${k.about}`).join("\n")), { type: "context", elements: [{ type: "mrkdwn", text: "run one with `!skill name`" }] });

  blocks.push(header("GitHub"));
  const gh = app.config.githubClientId ? await account(app, user).catch(() => null) : null;
  if (gh) blocks.push({ ...md(`Connected as \`${gh.login}\``), accessory: button("breezy_github_off", "Disconnect", "x", "danger") });
  else if (app.config.githubClientId) blocks.push({ ...md("Connect to read your private repos (in DMs) and make changes you confirm."), accessory: button("breezy_github_on", "Connect") });
  else blocks.push(md("_GitHub sign-in isn't set up._"));

  if (owner) {
    blocks.push(header("Owner"), md(budgetText(app, true)), md(`Dashboard: ${app.config.origin}/admin  (run \`/breezy admin\` for the code)`));
  }
  blocks.push({ type: "divider" }, { type: "actions", elements: [button("breezy_home_optout", "Opt out and forget me", "x", "danger")] });
  return { type: "home", blocks };
}
