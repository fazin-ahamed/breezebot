import { DAY, now } from "../store";
import type { App } from "./turn";
import {behavior} from "./adaptive";
import { skill } from "../tools/skills";

// No prompts, names, results or arguments enter a proposed workflow. Only
// ratings from the requester count. A thumbs-down vetoes a proposed skill.
const steps: Record<string, string> = {
  search_slack: "find the relevant public Slack messages",
  read_channel: "check the channel history",
  read_thread: "read the relevant thread replies",
  github: "check the repository at a specific revision",
  fetch_url: "read the primary source",
  ysws_lookup: "look up program rules and grant prices",
  ysws_check: "verify program claims and grant arithmetic",
  hackclub_info: "check current program dates and shops",
  project_context: "look up the project's decisions and blockers",
  recall_memory: "recall related earlier decisions",
  research: "compare sources and flag unresolved claims",
  code_mode: "filter and calculate locally",
};
export function suggestions(app: App) {
  const groups = new Map<string, { tools: string[]; ok: number; up: number; bad: number }>();
  for (const r of app.store.all(
    `SELECT t.tools,t.status,r.vote FROM turns t LEFT JOIN ratings r ON r.turn=t.id AND r.user=t.user
 WHERE t.at>? AND t.tools!='[]' AND t.status IN ('ok','error','timeout') ORDER BY t.at DESC LIMIT 1500`,
    now() - 30 * DAY,
  )) {
    const tools = [...new Set<string>(JSON.parse(r.tools))].filter((t) => t !== "load_tools");
    if (!tools.length || tools.length > 5 || tools.some((t) => !Object.hasOwn(steps, t))) continue;
    const key = tools.join(",");
    const row = groups.get(key) ?? { tools, ok: 0, up: 0, bad: 0 };
    if (r.status !== "ok" || r.vote === "down") row.bad++;
    else {
      row.ok++;
      if (r.vote === "up") row.up++;
    }
    groups.set(key, row);
  }
  return [...groups.values()]
    .filter((g) => g.bad >= 2 || (!g.bad && g.ok >= 3 && g.up >= 1 && g.tools.length >= 2))
    .map((g) => {
      const name = "flow-" + Bun.hash(g.tools.join(",")).toString(16).slice(0, 10);
      const about = "When asked to " + steps[g.tools[0]!]! + " and " + steps[g.tools.at(-1)!]!;
      const body =
        g.tools.map((t, i) => `${i + 1}. ${steps[t]} using ${t} if available and relevant.`).join("\n") +
        "\nCite the evidence and flag uncertainty. Respect current access.";
      return { ...g, name, about, body, regression: g.bad >= 2 };
    })
    .filter((g) => !app.store.get("dismiss:" + g.name) && (g.regression || (!skill(app, g.name)&& !behavior.skills.some(s=>s.name===g.name))))
    .slice(0, 10);
}
