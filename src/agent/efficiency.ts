import { skillResultRedactor } from "@mastra/memory/hooks";
import type { Def } from "../tools/common";
import { looksSecret } from "../memory/facts";

const select: Record<string, RegExp> = {
  project_roster: /reviewers?|organi[sz]ers?|maintainers?|mentors?|leads?|team|roster|staff/i,
  member_activity: /<@|activity|background|check|profile/i,
  list_channels: /channels|which channel|find.*channel/i,
  pins_and_bookmarks: /pin|bookmark/i,
  channel_info: /<#|channel|topic/i,
  search_emoji: /emoji/i,
  private_search: /private/i,
  member_email: /e-?mail/i,
  who_can_see: /who can see|visibility|access|members/i,
  hackclub_info: /club|ysws|grant|shop|program|phantom|torque|tty|taiyaki|embassy|forge|crossroads/i,
  github_write: /create|comment|open (?:a|an)|close|merge|edit|publish|push|write|update/i,
  my_schedules: /schedule|cancel|pause|resume|list|delete|reminders|watches/i,
  watch_github: /watch|alert|notify|deploy|checks/i,
  watch_catalog: /watch|alert|notify|deadline|changes|track|ping me|let me know/i,
  remind_me: /remind|later|tomorrow|deadline|in \d/i,
  schedule_prompt: /every|schedule|daily|weekly|cron/i,
  background_job: /background|job|deep dive|take your time|delegate/i,
  vm_process: /process|status|stop|cancel|log|tail|kill/i,
  run_command: /run|command|terminal|execute|process|shell|vm/i,
  workspace: /workspace|files?|edit|write|create|artifact|download/i,
  search_repo_clone: /github|repo|clone|source|codebase/i,
};
export function relevant(d: Def, intent: string) {
  return select[d.name]?.test(intent) ?? true;
}

const redact = skillResultRedactor({
  toolNames: [
    "skill",
    "skill_reference",
    "load_tools",
    "read_file",
    "github",
    "search_repo_clone",
    "fetch_url",
    "read_channel",
    "read_thread",
    "search_slack",
    "project_roster",
    "private_search",
    "member_email",
    "email",
    "workspace",
    "run_command",
    "code_mode",
    "ysws_lookup",
    "hackclub_info",
  ],
});
export const beforeObservation: typeof redact = (input) => {
  const messages = redact(input)?.messages ?? input.messages;
  return {
    messages: messages.map((m) => ({
      ...m,
      content: {
        ...m.content,
        parts: m.content.parts.map((p) => {
          if (p.type === "text" && looksSecret(p.text)) return { ...p, text: "[sensitive message omitted]" };
          if (p.type === "tool-invocation")
            return {
              ...p,
              toolInvocation: { ...p.toolInvocation, args: {}, result: "[tool data omitted, retain the final answer]" },
            };
          return p;
        }),
      },
    })),
  };
};

// Only change the outgoing provider request. Preserve every current-step result,
// final answer, user message and the original stored transcript.
export function compactPrompt<T extends { role: string; content: unknown }>(prompt: T[]): T[] {
  const last = prompt.findLastIndex((m) => m.role === "user");
  if (last < 1) return prompt;
  return prompt.flatMap((m, i) => {
    if (i >= last || !Array.isArray(m.content)) return [m];
    if (m.role === "tool") return [];
    if (m.role !== "assistant") return [m];
    const content = m.content.filter((p) => p.type !== "tool-call" && p.type !== "tool-result" && p.type !== "reasoning");
    return content.length ? [{ ...m, content }] : [];
  });
}
