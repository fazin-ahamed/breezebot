// Turns any Slack file into something the model can read: text, an image or a PDF.
import { inflateRawSync } from "node:zlib";
import type { App } from "../core/turn";
import { cut } from "./text";

export type Read =
  | { kind: "text"; text: string }
  | { kind: "image"; data: Uint8Array; mediaType: string }
  | { kind: "pdf"; data: Uint8Array; name: string }
  | { kind: "none"; why: string };

const MB = 1_048_576;
const TEXT_MIME = /^(text\/|application\/(json|javascript|xml|x-sh|toml|yaml|x-yaml|sql|x-httpd-php))/;
const TEXT_TYPE = /^(md|markdown|txt|csv|tsv|log|rs|ts|tsx|js|jsx|py|go|rb|java|kt|c|h|cpp|cs|swift|php|sh|json|yaml|yml|toml|xml|html|css|sql|diff|patch|env\.example)$/;

// A small zip reader for Office files, with a cap on what it inflates.
export function unzip(data: Uint8Array, want: (name: string) => boolean, limit = 8 * MB): Map<string, string> {
  const b = Buffer.from(data);
  let end = b.length - 22;
  while (end >= 0 && b.readUInt32LE(end) !== 0x06054b50) end--;
  if (end < 0) throw new Error("not a zip file");
  const count = b.readUInt16LE(end + 10);
  let at = b.readUInt32LE(end + 16);
  const out = new Map<string, string>();
  let total = 0;
  for (let i = 0; i < count && at + 46 <= b.length; i++) {
    if (b.readUInt32LE(at) !== 0x02014b50) break;
    const method = b.readUInt16LE(at + 10);
    const size = b.readUInt32LE(at + 20);
    const nameLen = b.readUInt16LE(at + 28), extra = b.readUInt16LE(at + 30), comment = b.readUInt16LE(at + 32);
    const local = b.readUInt32LE(at + 42);
    const name = b.toString("utf8", at + 46, at + 46 + nameLen);
    at += 46 + nameLen + extra + comment;
    if (!want(name) || local + 30 > b.length) continue;
    const start = local + 30 + b.readUInt16LE(local + 26) + b.readUInt16LE(local + 28);
    const raw = b.subarray(start, start + size);
    const content = method === 0 ? raw : method === 8 ? inflateRawSync(raw, { maxOutputLength: limit - total }) : null;
    if (!content) continue;
    total += content.length;
    if (total > limit) throw new Error("file is too big to open");
    out.set(name, content.toString("utf8"));
  }
  return out;
}

const decodeXml = (s: string) => s.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&apos;/g, "'").replace(/&#(\d+);/g, (_, n) => String.fromCodePoint(Number(n))).replace(/&amp;/g, "&");
const byNumber = (a: string, b: string) => Number(a.match(/\d+/)?.[0] ?? 0) - Number(b.match(/\d+/)?.[0] ?? 0);

export function officeText(data: Uint8Array, ext: string): string {
  if (ext === "docx") {
    const xml = unzip(data, (n) => n === "word/document.xml").get("word/document.xml") ?? "";
    return decodeXml(xml.replace(/<\/w:p>/g, "\n").replace(/<w:tab\/>/g, "\t").replace(/<w:br\/>/g, "\n").replace(/<\/w:tc>/g, " | ").replace(/<[^>]+>/g, "")).replace(/\n{3,}/g, "\n\n").trim();
  }
  if (ext === "pptx") {
    const slides = unzip(data, (n) => /^ppt\/slides\/slide\d+\.xml$/.test(n));
    return [...slides.keys()].sort(byNumber).map((k, i) => `slide ${i + 1}: ${decodeXml([...slides.get(k)!.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join(" "))}`).join("\n");
  }
  const parts = unzip(data, (n) => n === "xl/sharedStrings.xml" || /^xl\/worksheets\/sheet\d+\.xml$/.test(n));
  const shared = [...(parts.get("xl/sharedStrings.xml") ?? "").matchAll(/<si>([\s\S]*?)<\/si>/g)].map((m) => decodeXml([...m[1]!.matchAll(/<t[^>]*>([^<]*)<\/t>/g)].map((t) => t[1]).join("")));
  return [...parts.keys()].filter((k) => k.includes("worksheets")).sort(byNumber).map((k, i) => {
    const rows = [...parts.get(k)!.matchAll(/<row[^>]*>([\s\S]*?)<\/row>/g)].slice(0, 300).map((row) =>
      [...row[1]!.matchAll(/<c([^>]*?)(?:\/>|>([\s\S]*?)<\/c>)/g)].map((c) => {
        const v = /<v>([^<]*)<\/v>/.exec(c[2] ?? "")?.[1] ?? /<t[^>]*>([^<]*)<\/t>/.exec(c[2] ?? "")?.[1] ?? "";
        return /t="s"/.test(c[1]!) ? shared[Number(v)] ?? "" : decodeXml(v);
      }).join(" | "));
    return `sheet ${i + 1}:\n${rows.join("\n")}`;
  }).join("\n\n");
}

// Large pictures are scaled down: fewer tokens, and under the size limit.
export async function fitImage(data: Uint8Array, mediaType: string): Promise<{ data: Uint8Array; mediaType: string }> {
  const Img = (Bun as any).Image;
  const meta = await new Img(data).metadata();
  if (data.length <= 1.5 * MB && Math.max(meta.width ?? 0, meta.height ?? 0) <= 1600) return { data, mediaType };
  const small = await new Img(data).resize(1600, 1600, { fit: "inside" }).jpeg({ quality: 82 }).bytes();
  return { data: new Uint8Array(small), mediaType: "image/jpeg" };
}

export async function fileInfo(app: App, f: { id?: string; url_private?: string; mode?: string }) {
  return f.url_private && (f as any).mimetype ? f : (await app.slack.call("files.info", { file: f.id })).file;
}

export async function readSlackFile(app: App, file: any, maxChars = 12_000): Promise<Read> {
  const url = file.url_private_download ?? file.url_private;
  const ext = String(file.filetype ?? "").toLowerCase();
  const mime = String(file.mimetype ?? "");
  const size = Number(file.size ?? 0);
  const text = (t: string): Read => ({ kind: "text", text: cut(t, maxChars) });
  const get = (max: number) => app.slack.download(url, max);
  try {
    // Voice and video clips: Slack's own transcript costs nothing.
    if (/^(audio|video)\//.test(mime) || file.subtype === "slack_audio" || file.subtype === "slack_video") {
      if (file.vtt) return text(`transcript:\n${new TextDecoder().decode(await app.slack.download(file.vtt, MB)).replace(/^WEBVTT.*$|^\d+$|^[\d:.]+ --> [\d:.]+.*$/gm, "").replace(/\n{2,}/g, "\n").trim()}`);
      const preview = file.transcription?.preview?.content;
      return preview ? text(`transcript${file.transcription.preview.has_more ? " (start only)" : ""}: ${preview}`) : { kind: "none", why: "a clip with no transcript" };
    }
    if (file.mode === "email" || ext === "email") return text(`email: ${file.subject ?? file.title ?? ""}\n${file.plain_text ?? file.preview_plain_text ?? ""}`);
    if (/^image\/(png|jpeg|webp|gif)$/.test(mime)) {
      if (size > 12 * MB) return { kind: "none", why: "the image is over 12 MB" };
      return { kind: "image", ...(await fitImage(await get(12 * MB), mime)) };
    }
    if (mime === "application/pdf" || ext === "pdf") return size > 6 * MB ? { kind: "none", why: "the PDF is over 6 MB" } : { kind: "pdf", data: await get(6 * MB), name: file.name ?? "file.pdf" };
    if (ext === "docx" || ext === "xlsx" || ext === "pptx") return size > 8 * MB ? { kind: "none", why: "the file is over 8 MB" } : text(officeText(await get(8 * MB), ext));
    const canvas = ext === "quip" || file.mode === "quip" || file.mode === "canvas";
    if (canvas || file.mode === "snippet" || TEXT_MIME.test(mime) || TEXT_TYPE.test(ext)) {
      if (size > MB) return { kind: "none", why: "the text file is over 1 MB" };
      let body = new TextDecoder().decode(await get(MB));
      if (canvas) body = decodeXml(body
        .replace(/<a\b[^>]*href="https:\/\/[\w.-]+\.slack\.com\/(?:team|user_profile)\/([UW][A-Z0-9]+)"[^>]*>[^<]*<\/a>/gi, "&lt;@$1&gt;")
        .replace(/<\/(?:p|li|div|tr)>|<br\s*\/?>/gi, "\n")
        .replace(/<(?!@[UW][A-Z0-9]+>)[^>]+>/g, " ").replace(/[ \t]+/g, " "));
      return text(body);
    }
    return { kind: "none", why: `i can't open ${ext || mime || "that"} files` };
  } catch (error) {
    return { kind: "none", why: (error as Error).message };
  }
}

// A content part for the model from an image or PDF.
export const filePart = (r: Read) =>
  r.kind === "image" ? { type: "image", image: r.data, mediaType: r.mediaType }
    : r.kind === "pdf" ? { type: "file", data: r.data, mediaType: "application/pdf", filename: r.name }
      : null;
