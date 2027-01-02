// Delivery: a working status while tools run (Slack's task stream), then the
// answer as a markdown block, plus any buttons and files.
import { canDeliver } from "../core/access";
import { replyThread, type App, type Turn } from "../core/turn";
import { cut, markdownBlocks, safeOutput } from "./text";

export function progressReporter(app: App, turn: Turn) {
  const thread = replyThread(turn);
  let ts: string | null = null;
  let step = 0;
  let title = "";
  let failed = false;
  let chain: Promise<void> = Promise.resolve();
  const chunk = (id: number, text: string, status: string) => ({ type: "task_update", id: `step-${id}`, title: cut(text, 200), status });

  const show = async (label: string) => {
    if (failed || label === title || step >= 30) return;
    if (!thread) {
      await app.slack.call("assistant.threads.setStatus", { channel_id: turn.channel, thread_ts: turn.ts, status: `is ${label}…` }).catch(() => {});
      return;
    }
    const chunks = [...(step ? [chunk(step, title, "complete")] : []), chunk(step + 1, label, "in_progress")];
    step++;
    title = label;
    try {
      if (ts) await app.slack.call("chat.appendStream", { channel: turn.channel, ts, chunks });
      else {
        const r = await app.slack.call("chat.startStream", { channel: turn.channel, thread_ts: thread, recipient_team_id: app.config.teamId, recipient_user_id: turn.user, task_display_mode: "plan", chunks });
        ts = r.ts;
      }
    } catch {
      // Streaming isn't available here; the plain status still shows.
      failed = true;
      await app.slack.call("assistant.threads.setStatus", { channel_id: turn.channel, thread_ts: thread, status: `is ${label}…` }).catch(() => {});
    }
  };

  return {
    progress: (label: string) => (chain = chain.then(() => show(label))),
    async thinking() {
      await app.slack.call("assistant.threads.setStatus", { channel_id: turn.channel, thread_ts: thread ?? turn.ts, status: "is thinking…" }).catch(() => {});
    },
    // Close the stream; returns true if the final text went into it.
    async finish(blocks: object[] | null, state: "complete" | "error"): Promise<boolean> {
      await chain;
      await app.slack.call("assistant.threads.setStatus", { channel_id: turn.channel, thread_ts: thread ?? turn.ts, status: "" }).catch(() => {});
      if (!ts) return false;
      try {
        await app.slack.call("chat.stopStream", { channel: turn.channel, ts, chunks: [chunk(step, title, state)], ...(blocks ? { blocks } : {}) });
        return !!blocks;
      } catch {
        return false;
      }
    },
  };
}

export async function upload(app: App, channel: string, thread: string | undefined, name: string, data: Uint8Array, comment?: string) {
  const slot = await app.slack.call("files.getUploadURLExternal", { filename: name, length: data.byteLength });
  const put = await app.fetch(slot.upload_url, { method: "POST", body: data as any, signal: AbortSignal.timeout(30_000) });
  if (!put.ok) throw new Error("file upload failed");
  await app.slack.call("files.completeUploadExternal", { files: [{ id: slot.file_id, title: name }], channel_id: channel, ...(thread ? { thread_ts: thread } : {}), ...(comment ? { initial_comment: comment } : {}) });
}

export async function post(app: App, channel: string, thread: string | undefined, text: string, extra: object[] = []) {
  const clean = safeOutput(text);
  const send = (blocks: object[]) => app.slack.call("chat.postMessage", { channel, thread_ts: thread, text: cut(clean, 3900), blocks, unfurl_links: false, unfurl_media: false });
  try { return await send([...markdownBlocks(clean), ...extra]); }
  catch (error) {
    // A workspace that doesn't take the rating buttons still gets the answer.
    if (!extra.length) throw error;
    return send(markdownBlocks(clean));
  }
}

export async function ephemeral(app: App, channel: string, user: string, thread: string | undefined, text: string, blocks?: object[]) {
  return app.slack.call("chat.postEphemeral", { channel, user, thread_ts: thread, text, ...(blocks ? { blocks } : { blocks: markdownBlocks(safeOutput(text)) }) });
}

// Sends the finished answer. Private content is re-checked first, and cards with
// someone's draft are only shown to them.
export async function deliver(app: App, turn: Turn, text: string, progress?: ReturnType<typeof progressReporter>, footer: object[] = []): Promise<boolean> {
  const thread = replyThread(turn);
  if (!(await canDeliver(app, turn))) {
    await progress?.finish(null, "error");
    await post(app, turn.channel, thread, "your access to that channel changed, so i'm not sending that.");
    return false;
  }
  const clean = safeOutput(text);
  const streamed = clean ? await progress?.finish([...markdownBlocks(clean), ...footer], "complete") : (await progress?.finish(null, "complete"), false);
  if (!streamed && clean) await post(app, turn.channel, thread, clean, footer);
  for (const card of turn.cards) {
    if (turn.isDM) await app.slack.call("chat.postMessage", { channel: turn.channel, thread_ts: thread, text: card.text, blocks: card.blocks });
    else await ephemeral(app, turn.channel, turn.user, thread, card.text, card.blocks);
  }
  for (const file of turn.uploads) await upload(app, turn.channel, thread, file.name, file.data);
  return true;
}
