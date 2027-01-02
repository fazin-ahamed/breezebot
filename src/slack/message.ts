// Everything a Slack message carries besides its plain text: forwarded and
// quoted messages, link previews, app cards and blocks. All of it is untrusted.
import { cut } from "./text";

function blockText(node: any): string {
  if (!node || typeof node !== "object") return "";
  if (Array.isArray(node)) return node.map(blockText).join("");
  switch (node.type) {
    case "text": return typeof node.text === "string" ? node.text : blockText(node.text);
    case "plain_text": case "mrkdwn": case "markdown": return String(node.text ?? "");
    case "link": return node.text ? `${node.text} (${node.url})` : String(node.url ?? "");
    case "user": return `<@${node.user_id}>`;
    case "channel": return `<#${node.channel_id}>`;
    case "emoji": return `:${node.name}:`;
    case "usergroup": return "@group";
    case "broadcast": return `@ ${node.range}`;
    case "rich_text_section": case "rich_text_preformatted": case "rich_text_quote": return `${blockText(node.elements)}\n`;
    case "rich_text_list": return (node.elements ?? []).map((e: any) => `- ${blockText(e)}`).join("");
    default: {
      const parts = [node.text && blockText(node.text), node.fields && node.fields.map(blockText).join("\n"), node.elements && blockText(node.elements), node.rows && node.rows.map((r: any) => (r ?? []).map(blockText).join(" | ")).join("\n")];
      const out = parts.filter(Boolean).join("\n");
      return out ? `${out}\n` : "";
    }
  }
}

function attachmentText(a: any): string {
  const body = [a.pretext, a.title && (a.title_link ? `${a.title} (${a.title_link})` : a.title), a.text || blockText(a.message_blocks?.map((b: any) => b.message?.blocks)) || blockText(a.blocks),
    ...(a.fields ?? []).map((f: any) => `${f.title}: ${f.value}`), a.footer].filter(Boolean).join("\n").trim();
  if (!body && !a.fallback) return "";
  const text = cut(body || a.fallback, 1500);
  if (a.is_msg_unfurl || a.is_share) return `[shared message${a.author_id ? ` from <@${a.author_id}>` : a.author_name ? ` from ${a.author_name}` : ""}${a.channel_id ? ` in <#${a.channel_id}>` : ""}${a.from_url ? ` ${a.from_url}` : ""}]\n${text}`;
  if (a.from_url) return `[link preview ${a.from_url}]\n${cut(text, 600)}`;
  return `[attachment]\n${text}`;
}

// The readable text of a message, including what's attached to it.
export function messageText(m: any, max = 4000): string {
  let text = String(m?.text ?? "").trim();
  if (!text && m?.blocks) text = blockText(m.blocks).trim();
  const extra = (m?.attachments ?? []).slice(0, 5).map(attachmentText).filter(Boolean).join("\n");
  return cut([text, extra].filter(Boolean).join("\n"), max);
}

export const attachmentsText = (m: any) => (m?.attachments ?? []).slice(0, 5).map(attachmentText).filter(Boolean).join("\n");
