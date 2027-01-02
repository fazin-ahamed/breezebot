import { z } from "zod";
import worker from "../../assets/worker.py" with { type: "text" };
import { type Ctx, type Def } from "./common";
import { runInVm } from "./sandbox";
import { safeUrl } from "./web";
import { DAY, now } from "../store";

const action =
  "exec sudo -n -u breezy-worker env -i PATH=/usr/bin:/bin /opt/breezy-worker/venv/bin/python -I -c 'import base64;exec(base64.b64decode(\"" +
  Buffer.from(worker).toString("base64") +
  "\"))'";
const enabled = (config: Ctx["app"]["config"]) => !!(config.instaboxKey && config.instaboxMachine);
export async function perform(ctx: Ctx, input: Record<string, unknown>) {
  const { app, turn } = ctx;
  const key = `worker:${turn.user}:${Math.floor(now() / DAY)}`;
  const count = app.store.get<number>(key) ?? 0;
  if (!turn.isOwner && count >= 5) throw Error("five sandbox media or browser actions per person a day");
  if (turn.uploads.length >= 3) throw Error("three attachments per reply");
  app.store.put(key, count + 1, DAY);
  const result = await runInVm(app, action, {
    input: JSON.stringify(input),
    signal: turn.signal,
    timeout: 65,
    tail: 990000,
    progress: turn.progress,
  }).catch((error) => {
    app.store.put(key, Math.max(0, (app.store.get<number>(key) ?? 1) - 1), DAY);
    throw error;
  });
  turn.signal.throwIfAborted();
  if (result.exit || result.truncated || result.timedOut) throw Error("the sandbox couldn't finish that page or media job");
  const { name, data, ...report } = JSON.parse(result.stdout);
  if (data) {
    const bytes = Buffer.from(data, "base64");
    if (!["page.jpg", "voice.mp3", "preview.gif"].includes(name) || !bytes.length || bytes.length > 700000)
      throw Error("invalid attachment");
    turn.uploads.push({ name, data: bytes });
    report.attached = name;
  }
  return report;
}

export const workerTools: Def[] = [
  {
    name: "browse_page",
    group: "browser",
    needs: enabled,
    description:
      "Render a public HTTPS page in a clean browser. Follow up to three exact link labels, inspect visible text and optionally attach a screenshot. GET only, no login or forms.",
    input: z.object({
      url: z.string().max(1500),
      links: z.array(z.string().max(100)).max(3).optional(),
      mobile: z.boolean().optional(),
      capture: z.boolean().optional(),
    }),
    progress: () => "opening a clean browser",
    run: async (a, ctx) => {
      const url = await safeUrl(a.url);
      if (url.port || url.username || url.password || url.protocol !== "https:") throw Error("public HTTPS pages only");
      const supplied = ctx.turn.text.match(/https?:\/\/[^\s<>|]+/gi) ?? [];
      if (
        !supplied.some((raw) => {
          try {
            const target = new URL(raw.replace(/[.,!?]+$/, ""));
            target.protocol = "https:";
            return target.href === url.href;
          } catch {
            return false;
          }
        })
      )
        throw Error("give me the public page link to open");
      return perform(ctx, { ...a, op: "browse", url: url.href });
    },
  },
  {
    name: "voice_media",
    group: "media",
    needs: enabled,
    description:
      "Offline English speech synthesis (speak), transcription (transcribe), audio extraction (mp3) or a 3-second video preview (gif). For input media use the requester's current attachment. First 120 seconds only.",
    input: z.object({
      op: z.enum(["speak", "transcribe", "mp3", "gif"]),
      text: z.string().trim().min(1).max(1100).optional(),
      file: z.string().optional(),
    }),
    progress: (a) =>
      a.op === "speak" ? "making a voice note" : a.op === "transcribe" ? "transcribing audio" : "converting media",
    run: async (a, ctx) => {
      if (a.op === "speak") {
        if (!a.text) return { error: "give me the words to read" };
        return perform(ctx, { op: a.op, text: a.text });
      }
      const attached = ctx.turn.files.find((f) => (a.file ? f.id === a.file : true));
      if (!attached) return { error: "attach the audio or video to this message" };
      const { file } = await ctx.app.slack.call("files.info", { file: attached.id });
      if (file.user !== ctx.turn.user || !/^(audio|video)\//.test(file.mimetype))
        return { error: "use your own audio or video attachment" };
      const bytes = await ctx.app.slack.download(file.url_private_download ?? file.url_private, 4_000_000);
      return perform(ctx, { op: a.op, data: Buffer.from(bytes).toString("base64") });
    },
  },
];
