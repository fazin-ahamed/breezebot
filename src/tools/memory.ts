import {projectContext} from "../memory/project";
import { z } from "zod";
import { addFact, factLine, forgetFact, learningPaused, recall, shownHere, supersede, visibleSql, type Fact } from "../memory/facts";
import { replyThread } from "../core/turn";
import type { Def } from "./common";

export const memoryTools: Def[] = [
 { name:"project_context",group:"core",description:"Look up visible project decisions, deadlines, blockers and linked repos, channels and people by project name, tag or repo.",input:z.object({query:z.string().trim().min(2).max(100)}),run:async(a,ctx)=>projectContext(ctx.app,ctx.turn,a.query) },
  {
    name: "recall_memory", group: "core",
    description: "Search what Breezy remembers from earlier conversations that's visible here (decisions, deadlines, preferences, projects).",
    input: z.object({ query: z.string().min(2) }),
    run: async (a, ctx) => (await recall(ctx.app, ctx.turn, a.query, 8)).map(factLine),
  },
  {
    name: "remember", group: "core",
    description: "Save a fact the person asked you to remember, or a standing preference they stated. Short, in third person.",
    input: z.object({ fact: z.string().min(4).max(400), kind: z.enum(["preference", "decision", "deadline", "blocker", "next", "open", "fact"]), subject: z.string().max(40).optional(), replaces: z.string().optional().describe("id of the memory this updates") }),
    run: async (a, ctx) => {
      if (learningPaused(ctx.app, ctx.turn.user)) return { error: "learning is paused for you" };
      const f = addFact(ctx.app, { user: ctx.turn.user, scope: ctx.turn.isDM ? "user" : "channel", channel: ctx.turn.channel, thread: replyThread(ctx.turn) ?? ctx.turn.ts, private: ctx.turn.channelType === "channel" ? 0 : 1, kind: a.kind, subject: a.subject ?? "", body: a.fact, ts: ctx.turn.ts });
      if (!f) return { error: "i don't store secrets" };
      if (a.replaces) {
        const old = ctx.app.store.one<Fact>("SELECT * FROM facts WHERE id = ?", a.replaces);
        if (old && old.id!==f.id && shownHere(ctx.turn,old) && old.user === ctx.turn.user) supersede(ctx.app, old.id, f.id);
      }
      return { saved: f.id };
    },
  },
  {
    name: "manage_memory", group: "memory",
    description: "List, forget or correct remembered facts, or pause/resume learning for the requester.",
    input: z.object({ op: z.enum(["list", "forget", "forget_all", "correct", "pause", "resume"]), id: z.string().optional(), fact: z.string().max(400).optional() }),
    run: async (a, ctx) => {
      const { app, turn } = ctx;
      switch (a.op) {
        case "list": {
          const v = visibleSql(turn);
          return app.store.all<Fact>(`SELECT * FROM facts WHERE ${v.where} ORDER BY updated DESC LIMIT 30`, ...v.args).filter((f) => shownHere(turn, f)).map(factLine);
        }
        case "forget": return { forgotten: !!a.id && forgetFact(app, turn, a.id) };
        case "forget_all": {
          const rows = app.store.all<{ id: string }>("SELECT id FROM facts WHERE user = ?", turn.user);
          for (const r of rows) app.store.dropFact(r.id);
          return { forgotten: rows.length };
        }
        case "correct": {
          const old = a.id ? app.store.one<Fact>("SELECT * FROM facts WHERE id = ?", a.id) : null;
          if (!old || !shownHere(turn,old) || old.user !== turn.user || !a.fact) return { error: "give the id of your own memory and the new text" };
          const f = addFact(app, { ...old, id: undefined, body: a.fact, kind: "correction", evidence: JSON.stringify([old.id]), vector: null });
          if (!f) return { error: "i don't store secrets" };
          if(old.id!==f.id) supersede(app, old.id, f.id);
          return { saved: f.id };
        }
        case "pause": app.store.put(`learning:off:${turn.user}`, true); return { learning: "paused" };
        case "resume": app.store.del(`learning:off:${turn.user}`); return { learning: "on" };
      }
    },
  },
];
