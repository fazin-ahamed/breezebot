import { DAY, now } from "../store";
import type { App } from "./turn";
import { suggestions } from "./learning";
import { releaseState, localSource } from "./releases";
import { checkFix, openPr } from "../tools/self";

const topics: Record<string, string> = {
  github: "repository",
  ysws_lookup: "grant",
  ysws_check: "grant",
  search_slack: "slack",
  read_channel: "channel",
  read_thread: "thread",
  project_context: "project",
  recall_memory: "remember",
  research: "research",
  fetch_url: "website",
  hackclub_info: "shop",
  code_mode: "calculate",
};
// Public patches use only approved constants, never user text, channel IDs,
// message snippets or model-generated shell commands.
export function improvement(app: App, raw: string) {
  const config = JSON.parse(raw);
  const patterns = suggestions(app);
  for (const candidate of patterns) {
    if (!candidate.regression && config.skills.length < 12) {
      config.skills.push({ name: candidate.name, tools: candidate.tools });
      return { reason: "Teach a repeatedly successful read-only workflow", next: JSON.stringify(config, null, 2) + "\n" };
    }
  }
  const recent = app.store.all(
    "SELECT tools,cost FROM turns WHERE at>? AND status='ok' ORDER BY at DESC LIMIT 250",
    now() - 7 * DAY,
  );
  const counts = new Map<string, number>();
  for (const r of recent) {
    const tools: string[] = JSON.parse(r.tools);
    for (const t of new Set(tools)) {
      if (!Object.hasOwn(topics, t)) continue;
      const repeats = tools.filter((v) => v === t).length >= 3;
      if (repeats || r.cost >= 30000) counts.set(t, (counts.get(t) ?? 0) + 1);
    }
  }
  const failures = patterns.filter((g) => g.regression).flatMap((g) => g.tools);
  for (const t of [...failures, ...[...counts].filter(([, count]) => count >= 3).map(([t]) => t)]) {
    const topic = topics[t];
    if (!topic || config.tips[topic] || Object.keys(config.tips).length >= 10) continue;
    config.tips[topic] = failures.includes(t)
      ? "Try a different source if the first lookup fails."
      : "Start with one focused lookup and reuse the evidence.";
    return { reason: "Reduce repeated or failed " + topic + " lookups", next: JSON.stringify(config, null, 2) + "\n" };
  }
  return null;
}
const disabled = (app: App) =>
  ["paused", "release:off", "auto_fix:off", "learning:release:off"].some((k) => app.store.get(k));
export async function improve(app: App) {
  const state = releaseState();
  if (
    !state ||
    state.status !== "healthy" ||
    state.hold ||
    disabled(app) ||
    app.store.get("improve:cooldown") ||
    app.store.get("release:request")
  )
    return;
  const path = "src/auto/behavior.json";
  const raw = localSource(path, state.live);
  if (!raw) return;
  const patch = improvement(app, raw);
  if (!patch) return;
  app.store.put("improve:cooldown", true, DAY);
  try {
    const checked = await checkFix(app, [{ path, find: raw, replace: patch.next }]);
    if (disabled(app) || checked.sha !== state.live) return;
    const url = await openPr(
      app,
      checked,
      patch.reason,
      "Automatic improvement using aggregate tool signals only.\n\nAll sandbox checks passed. " +
        checked.metrics +
        ". Tested tree " +
        checked.testedTree +
        ".",
    );
    app.store.audit("system", "improvement_pr", url);
  } catch {
    app.store.audit("system", "improvement_deferred", "Could not verify a candidate. No automatic deployment.");
  }
}
