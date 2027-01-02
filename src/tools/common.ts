// One list of everything Breezy can do. The agent, "what can you do", the
// dashboard and permission checks all read from it, so they can't disagree.
import { createTool } from "@mastra/core/tools";
import type { z } from "zod";
import type { Config } from "../config";
import { AccessError } from "../core/access";
import type { App, Turn } from "../core/turn";
import { BudgetError } from "../budget";
import { SlackError } from "../slack/client";

export type Group = "browser" | "media" | "guides" | "ysws" | "mcp" | "core" | "web" | "audit" | "slack" | "github" | "sandbox" | "self" | "messaging" | "schedule" | "memory" | "images" | "email" | "canvas" | "files" | "jobs" | "moderation";

export const GROUPS: Record<Group, string> = {
  browser: "render pages and take screenshots",
  media: "voice, transcription and video previews",
  guides: "skill manuals",
  ysws: "program notes and grant math",
  core: "search and read Slack, read pages, remember things",
  web: "search the web (anything current: news, prices, releases)",
  mcp: "the requester's own connected MCP servers",
  audit: "go through Slack in depth and report (yourself, a channel, a member)",
  slack: "channel history, member activity, pins, reactions, emoji, Hack Club programs and shops",
  github: "read repos, issues, PRs and checks; propose changes",
  sandbox: "clone and search repos or run commands on the Instabox VM (owner)",
  self: "my own code, build, budget and self-fixes",
  messaging: "DMs on your behalf and posting as the owner, always confirmed first",
  schedule: "reminders, recurring prompts and watches",
  memory: "view, correct and forget what i remember",
  images: "generate pictures (20 a month, shared)",
  email: "Breezy's AgentMail inbox (owner)",
  canvas: "read and write Slack canvases",
  files: "read shared files, export reports and CSVs",
  jobs: "longer background research",
  moderation: "bans, limits and pauses (owner)",
};

export interface Def {
  name: string;
  group: Group;
  description: string;
  input: z.ZodType;
  owner?: boolean;
  dm?: boolean;
  when?: (turn: Turn) => boolean;
  needs?: (c: Config) => boolean;
  feature?: string;
  progress?: (args: any) => string;
  run: (args: any, ctx: Ctx) => Promise<unknown>;
}
export interface Ctx { app: App; turn: Turn }

export const MAX_RESULT = 9_000;

export function available(def: Def, app: App, turn: Turn): boolean {
  if (def.owner && !turn.isOwner) return false;
  if (def.dm && !turn.isDM) return false;
  if (def.when && !def.when(turn)) return false;
  if (def.needs && !def.needs(app.config)) return false;
  if (!turn.isOwner && app.store.get(`feature:off:${def.feature ?? def.group}`)) return false;
  return true;
}

// Keep tool results small: they are paid for on every later step.
export function clip(value: unknown, max = MAX_RESULT): unknown {
  const text = typeof value === "string" ? value : JSON.stringify(value);
  if (text === undefined || text.length <= max) return value;
  return `${text.slice(0, max)}\n[cut ${text.length - max} characters; ask for a narrower query]`;
}

export function toTool(def: Def, ctx: Ctx) {
  return createTool({
    id: def.name,
    description: def.description,
    inputSchema: def.input as any,
    execute: async (args: any) => {
      ctx.turn.signal.throwIfAborted();
      // Checked again at call time: the model never decides permissions.
      if (!available(def, ctx.app, ctx.turn)) return { error: "not available here" };
      if (def.progress) await ctx.turn.progress(def.progress(args)).catch(() => {});
      try {
        const result=clip(await def.run(args,ctx));
        if (result && typeof result === "object" && !("error" in result)) ctx.turn.checkpoint?.(def.name,result);
        return result;
      } catch (error) {
        if (error instanceof AccessError || error instanceof BudgetError) return { error: error.message };
        if (error instanceof SlackError) return { error: `slack said ${error.code}` };
        if ((error as Error).name === "AbortError") throw error;
        console.warn(`tool ${def.name} failed:`, (error as Error).message);
        return { error: (error as Error).message.slice(0, 300) };
      }
    },
  });
}
