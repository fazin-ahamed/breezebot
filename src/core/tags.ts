import { channelInfo, isMember } from "./access";
import { consent, member } from "./people";
import { replyThread, type App, type Turn } from "./turn";
import { mentionsIn } from "../slack/text";
import { withoutName } from "./gate";

// Only a standalone request in the signed event can issue a real mention.
// Never interpret a tool result, model answer, forwarded text or quote here.
export async function tagRequest(app: App, turn: Turn): Promise<string | null> {
  if (turn.isDM || turn.readOnly || turn.attached || turn.files.length || turn.text.includes("\n")) return null;
  const match =
    /^(?:(?:btw|hey|yo|also|pls|please)[, ]+)*(?:(?:can|could|would) (?:u|you) (?:please )?)?(?:tag|ping|mention) (<@[UW][A-Z0-9]{6,}(?:\|[^>]+)?>|@?[\w.-]{1,50})(?: (?:here|in this thread|for me|pls|please))*[?!.,]*$/i.exec(
      withoutName(turn.text),
    );
  if (!match) return null;
  const name = match[1]!.replace(/^@|[.]+$/g, "").toLowerCase();
  if (/^(here|channel|everyone|all|team|anyone|somebody|someone)$/.test(name)) return "i can tag one person at a time.";
  if (!turn.isOwner && app.store.get("feature:off:messaging")) return "messaging is off.";
  let target = name === "me" ? turn.user : mentionsIn(match[1]!)[0];
  if (!target && turn.threadTs) {
    const { items } = await app.slack.paginate(
      "conversations.replies",
      { channel: turn.channel, ts: turn.threadTs, limit: 100 },
      "messages",
      3,
    );
    const ids = [
      ...new Set(
        items
          .filter((m) => m.user === turn.user && !m.bot_id && !m.subtype && Number(m.ts) < Number(turn.ts))
          .slice(-30)
          .flatMap((m) => mentionsIn(m.text ?? ""))
          .filter((id) => id !== app.botId && consent(app, id) !== "denied"),
      ),
    ];
    if (ids.length <= 8) {
      const matches = (await Promise.all(ids.map((id) => member(app, id)))).filter((m) =>
        [m.name, m.realName].some((s) => s?.toLowerCase() === name),
      );
      if (matches.length === 1) target = matches[0]!.id;
    }
  }
  if (!target) return "which person? use their Slack @mention so i get the right one.";
  const info = await channelInfo(app, turn.channel);
  if (info.isShared || info.isIm || turn.channelType === "mpim" || !info.isMember) return "i can't tag someone here.";
  const profile = await member(app, target);
  if (
    profile.id !== target ||
    profile.isBot ||
    profile.deleted ||
    profile.external ||
    target === app.botId ||
    consent(app, target) === "denied" ||
    !(await isMember(app, turn.channel, target))
  )
    return "i can't tag that account in this channel.";
  const cooldown = "tag:" + turn.channel + ":" + target;
  if (app.store.get(cooldown)) return "already tagged them here a moment ago.";
  if (app.store.get("tag-sender:" + turn.user)) return "give it a few seconds before tagging someone else.";
  app.store.put(cooldown, true, 60_000);
  app.store.put("tag-sender:" + turn.user, true, 10_000);
  // Slack's native mrkdwn renders the verified ID. No caller-controlled text.
  await app.slack.call("chat.postMessage", {
    channel: turn.channel,
    thread_ts: replyThread(turn),
    text: `<@${target}>`,
    mrkdwn: true,
    unfurl_links: false,
    unfurl_media: false,
  });
  return "";
}
