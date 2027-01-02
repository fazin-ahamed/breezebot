// Builds the app from config. Tests pass a fake network here.
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { resetMemory } from "./agent/agent";
import { resetModels } from "./agent/models";
import { Budget, meteredFetch } from "./budget";
import { loadConfig, type Config } from "./config";
import type { App } from "./core/turn";
import { Slack } from "./slack/client";
import { Store } from "./store";

export async function createApp(overrides: Partial<Config> = {}, network: typeof fetch = fetch): Promise<App> {
  const config = loadConfig(overrides);
  mkdirSync(config.dataDir, { recursive: true, mode: 0o700 });
  const store = new Store(join(config.dataDir, "breezy.db"));
  const budget = new Budget(store);
  const metered = meteredFetch(budget, network);
  // Only OpenAI traffic is billed; everything else goes straight out.
  const routed = ((input: any, init?: any) => (String(input?.url ?? input).startsWith("https://api.openai.com/") ? metered(input, init) : network(input, init))) as typeof fetch;
  resetModels();
  resetMemory();
  const slack = new Slack(config.slackBotToken, network);
  const me = await slack.call("auth.test");
  if (config.teamId && me.team_id !== config.teamId) throw new Error("SLACK_TEAM_ID doesn't match the bot token");
  const domain = new URL(me.url ?? "https://slack.com").hostname.split(".")[0]!;
  return { config, store, budget, slack, fetch: routed, botId: me.user_id, botName: me.user, domain };
}
