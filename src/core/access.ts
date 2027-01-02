// Who may see which Slack content. Checked before reading and again before
// anything private is sent.
import { SlackError } from "../slack/client";
import type { App, Turn } from "./turn";

export interface ChannelInfo { id: string; name: string; isPrivate: boolean; isMember: boolean; isShared: boolean; isIm: boolean; topic: string; purpose: string; members?: number }

export async function channelInfo(app: App, channel: string): Promise<ChannelInfo> {
  const cached = app.store.get<ChannelInfo>(`channel:${channel}`);
  if (cached) return cached;
  const { channel: c } = await app.slack.call("conversations.info", { channel, include_num_members: true });
  return cacheChannel(app, channel, c);
}

function cacheChannel(app: App, channel: string, c: any): ChannelInfo {
  const info: ChannelInfo = {
    id: c.id, name: c.name ?? "dm", isPrivate: !!(c.is_private || c.is_im || c.is_mpim), isMember: c.is_member !== false,
    isShared: !!(c.is_shared || c.is_ext_shared || c.is_org_shared || c.is_pending_ext_shared), isIm: !!c.is_im, topic: c.topic?.value ?? "", purpose: c.purpose?.value ?? "", members: c.num_members,
  };
  app.store.put(`channel:${channel}`, info, 5 * 60_000);
  return info;
}

export async function isMember(app: App, channel: string, user: string): Promise<boolean> {
  const { items, complete } = await app.slack.paginate<string>("conversations.members", { channel, limit: 200 }, "members", 10);
  if (items.includes(user)) return true;
  if (!complete) throw new Error("could not check channel membership");
  return false;
}

export class AccessError extends Error {}

// Throws unless the requester may read this channel here. Private content only
// goes back into that same channel or to the requester's DM.
export async function assertReadable(app: App, turn: Turn, channel: string): Promise<ChannelInfo> {
  let info: ChannelInfo;
  try { info = await channelInfo(app, channel); } catch { throw new AccessError("i can't see that channel."); }
  if (info.isShared) throw new AccessError("i don't read externally shared channels.");
  if (!info.isPrivate) return info;
  if (info.isIm && channel !== turn.channel) throw new AccessError("that's someone's DM.");
  if (channel !== turn.channel && !turn.isDM) throw new AccessError("that channel is private. ask me in there or in a DM.");
  if (!info.isIm && !(await isMember(app, channel, turn.user))) throw new AccessError("that channel is private and you're not in it.");
  turn.privateSources.add(channel);
  return info;
}

// The owner token is only ever used for the owner, after checking whose it is.
export async function ownerToken(app: App, turn: Turn): Promise<string | null> {
  const token = app.config.ownerSearchToken;
  if (!token || !turn.isOwner) return null;
  const who = await app.slack.call("auth.test", {}, { token });
  return who.user_id === turn.user ? token : null;
}

// Pasted plain names don't carry a Slack ID. Never pick a fuzzy search hit
// or silently substitute the current channel for an unresolved name.
export async function readChannelId(app: App, turn: Turn, raw?: string): Promise<string> {
  if (!raw) return turn.channel;
  const id = raw.match(/^<#([CG][A-Z0-9]+)(?:\|[^>]*)?>$/)?.[1] ?? raw;
  if (/^[CGD][A-Z0-9]{6,}$/.test(id)) return id;
  const name = raw.replace(/^#/, "").toLowerCase();
  const token = turn.actionToken ? null : await ownerToken(app, turn);
  if ((token || turn.actionToken) && /^[a-z0-9_-]{1,80}$/.test(name)) {
    const { results } = await app.slack.call("assistant.search.context", {
      query: name, content_types: ["channels"], channel_types: ["public_channel"], limit: 20,
      ...(turn.actionToken ? { action_token: turn.actionToken } : {}),
    }, { signal: turn.signal, ...(token ? { token } : {}) });
    const hit = results?.channels?.find((c: any) => c.name === name && !c.is_archived);
    const channel = hit?.channel_id ?? hit?.permalink?.match(/\/archives\/(C[A-Z0-9]+)/)?.[1];
    if (channel && /^C[A-Z0-9]{6,}$/.test(channel)) {
      const { channel: c } = await app.slack.call("conversations.info", { channel }, { signal: turn.signal });
      if (publicWorkspaceChannel(c, channel) && c.name === name) return cacheChannel(app, channel, c).id;
    }
  }
  throw new AccessError("i couldn't match that name. tag the channel so i get its exact ID.");
}

// Only a targeted read can cause a join. Metadata checks, general searches and
// send/permission checks use assertReadable or channelInfo without side effects.
export function publicWorkspaceChannel(c: any, id: string): boolean {
  return c?.id === id && /^C[A-Z0-9]{6,}$/.test(id) && c.is_private === false &&
    !c.is_im && !c.is_mpim && !c.is_archived && !c.is_shared &&
    !c.is_ext_shared && !c.is_org_shared && !c.is_pending_ext_shared;
}

const joining = new WeakMap<App, Map<string, Promise<ChannelInfo>>>();

export async function joinPublicForRead(app: App, turn: Turn, channel: string): Promise<ChannelInfo> {
  turn.signal.throwIfAborted();
  if (turn.readOnly) throw new AccessError("i'm not in that channel and this run is read-only.");
  let pending = joining.get(app);
  if (!pending) joining.set(app, pending = new Map());
  let flight = pending.get(channel);
  if (!flight) {
    flight = join().finally(() => pending.delete(channel));
    pending.set(channel, flight);
  }
  const info = await flight;
  turn.signal.throwIfAborted();
  return info;

  async function join() {
    const { signal } = turn;
    const inspect = async () => (await app.slack.call("conversations.info", { channel, include_num_members: true }, { signal })).channel;
    // A cached public channel may since have become private or shared.
    let c = await inspect();
    if (!publicWorkspaceChannel(c, channel) || typeof c.is_member !== "boolean")
      throw new AccessError("i couldn't verify an active public channel in this workspace.");
    if (!c.is_member) {
      await turn.progress(`joining #${c.name}`).catch(() => {});
      signal.throwIfAborted();
      try {
        await app.slack.call("conversations.join", { channel }, { signal });
      } catch (error) {
        if (error instanceof SlackError && error.code === "missing_scope")
          throw new AccessError("i need channels:join to join public channels. the app owner can reinstall me.");
        if (!(error instanceof SlackError && error.code === "already_in_channel")) throw error;
      }
      app.store.del(`channel:${channel}`);
      app.store.del("channels:joined");
      c = await inspect();
      if (!publicWorkspaceChannel(c, channel) || c.is_member !== true)
        throw new AccessError("i couldn't verify membership after joining.");
      app.store.audit(turn.user, "join_public_channel", channel);
    }
    return cacheChannel(app, channel, c);
  }
}

export async function prepareChannelRead(app: App, turn: Turn, channel: string) {
  const info = await assertReadable(app, turn, channel);
  return info.isPrivate || info.isMember ? info : joinPublicForRead(app, turn, channel);
}

// Membership can change while a model is thinking.
export async function canDeliver(app: App, turn: Turn): Promise<boolean> {
  for (const channel of turn.privateSources) {
    if (channel === turn.channel && turn.channelType !== "im") {
      if (!await isMember(app, channel, turn.user)) return false;
      continue;
    }
    if (!turn.isDM) return false;
    const info = await channelInfo(app, channel);
    if (!info.isIm && !(await isMember(app, channel, turn.user))) return false;
  }
  return true;
}
