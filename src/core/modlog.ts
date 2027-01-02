// Moderation and failure notices for the owner's log channel, if one is set.
import { post } from "../slack/reply";
import type { App } from "./turn";

export async function logModeration(app: App, text: string) {
  if (!app.config.logsChannel) return;
  await post(app, app.config.logsChannel, undefined, text).catch((e) => console.warn("log channel:", e.message));
}
