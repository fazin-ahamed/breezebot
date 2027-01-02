// Who may see which Slack content. Checked before reading and again before
// anything private is sent.
import type { App, Turn } from "./turn";

export interface ChannelInfo { id: string; name: string; isPrivate: boolean; isMember: boolean; isShared: boolean; isIm: boolean; topic: string; purpose: string; members?: number }

export async function channelInfo(app: App, channel: string): Promise<ChannelInfo> {
  const cached = app.store.get<ChannelInfo>(`channel:${channel}`);
  if (cached) return cached;
  const { channel: c } = await app.slack.call("conversations.info", { channel, include_num_members: true });
  const info: ChannelInfo = {
    id: c.id, name: c.name ?? "dm", isPrivate: !!(c.is_private || c.is_im || c.is_mpim), isMember: c.is_member !== false,
    isShared: !!(c.is_ext_shared || c.is_org_shared), isIm: !!c.is_im, topic: c.topic?.value ?? "", purpose: c.purpose?.value ?? "", members: c.num_members,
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
