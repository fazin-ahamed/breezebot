// Finding and rewriting parts of a canvas. Changes wait for a click.
import { z } from "zod";
import { propose } from "../core/confirm";
import { cut } from "../slack/text";
import type { Def } from "./common";
import { fileFor } from "./media";

export const canvasTools: Def[] = [
  {
    name: "canvas_sections", group: "canvas",
    description: "Find sections (with ids) in a canvas by text or list its headings, or propose replacing/deleting one section (needs a click). Read a canvas with read_file.",
    input: z.object({ op: z.enum(["find", "headings", "replace", "delete"]), canvas_id: z.string().regex(/^F[A-Z0-9]+$/), text: z.string().max(200).optional(), section_id: z.string().optional(), markdown: z.string().max(8000).optional() }),
    run: async (a, ctx) => {
      await fileFor(ctx, a.canvas_id);
      if (a.op === "find" || a.op === "headings") {
        if (a.op === "find" && !a.text) return { error: "give text to find" };
        const r = await ctx.app.slack.call("canvases.sections.lookup", { canvas_id: a.canvas_id, criteria: a.op === "headings" ? { section_types: ["any_header"] } : { contains_text: a.text } });
        return { section_ids: (r.sections ?? []).map((s: any) => s.id).slice(0, 30) };
      }
      if (!a.section_id || (a.op === "replace" && !a.markdown)) return { error: "give the section id (and new markdown)" };
      propose(ctx.app, ctx.turn, "canvas_edit", a, a.op === "replace" ? `replace a canvas section with:\n${cut(a.markdown!, 2000)}` : "delete that canvas section", a.op === "replace" ? "Replace" : "Delete");
      return { waiting: "they have a button" };
    },
  },
];
