import type { Budget } from "../budget";
import type { Config } from "../config";
import type { Slack } from "../slack/client";
import type { Store } from "../store";

// Everything long-lived that the rest of Breezy needs.
export interface App {
  config: Config;
  store: Store;
  budget: Budget;
  slack: Slack;
  fetch: typeof fetch;
  botId: string;
  botName: string;
  domain: string;
}

export interface SlackFile { id: string; name?: string; mimetype?: string; size?: number; user?: string; url_private?: string }

// One signed request from one person. Identity comes only from these fields,
// never from message text, and every tool closes over it.
export interface Turn {
  user: string;
  userName: string;
  channel: string;
  // "im" is the DM with Breezy.
  channelType: "im" | "mpim" | "channel" | "group";
  ts: string;
  threadTs?: string;
  text: string;
  files: SlackFile[];
  // Forwarded messages, link previews and app cards on this message.
  attached?: string;
  actionToken?: string;
  isOwner: boolean;
  isDM: boolean;
  signal: AbortSignal;
  // Private channels whose content entered this turn.
  privateSources: Set<string>;
  // Tool groups loaded for this turn.
  groups: Set<string>;
  // Only public, permission-independent findings can survive an interrupted job.
  trace?:(name:string)=>void;
  readOnly?:boolean;
  selfEdit?: { read: Set<string>; outcome?: string; testing?: boolean };
  checkpoint?: (name:string,result:unknown)=>void;
  // Short lines shown to the person while tools run.
  progress: (label: string) => Promise<void>;
  // Posted by tools that need the person to click before anything happens.
  cards: { text: string; blocks: object[] }[];
  // Files to upload with the reply.
  uploads: { name: string; data: Uint8Array; title?: string }[];
}

// Replies go back into the thread the message came from. A top-level DM stays
// top-level so the DM reads like a chat.
export const replyThread = (t: Pick<Turn, "isDM" | "threadTs" | "ts">) => t.threadTs ?? (t.isDM ? undefined : t.ts);
export const conversationKey = (t: Pick<Turn, "channel" | "isDM" | "threadTs" | "ts">) => `${t.channel}:${replyThread(t) ?? "dm"}`;
