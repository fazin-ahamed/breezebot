// The full capability list, plus the confirmation actions behind the buttons.
import { callContext } from "../budget";
import { onConfirm } from "../core/confirm";
import type { App } from "../core/turn";
import { cut } from "../slack/text";
import type { Def } from "./common";
import {calculators} from "../core/adaptive";
import {codeMode} from "./compute";
import { controlTools } from "./control";
import { emailTools, sendMail } from "./email";
import { githubTools, executeWrite } from "./github";
import { EMOJIBOT, mediaTools, squarePng } from "./media";
import { upload } from "../slack/reply";
import { memoryTools } from "./memory";
import { messagingTools, sendAsOwner, sendPost, sendRelay } from "./messaging";
import { canvasTools } from "./canvas";
import { researchTools } from "./research";
import { callTool, mcpTools } from "./mcp";
import { processAction,executeCommand, sandboxTools } from "./sandbox";
import { scheduleTools } from "./schedule";
import { openPr, selfTools } from "./self";
import { auditTools } from "./audit";
import { skillTools } from "./skills";
import { projectRoster } from "./roster";
import { slackTools } from "./slack";
import { workerTools } from "./worker";
import { webTools } from "./web";

export const ALL_TOOLS: Def[] = [
  ...calculators,codeMode,...slackTools, projectRoster, ...workerTools, ...webTools, ...memoryTools, ...mediaTools, ...githubTools, ...sandboxTools,
  ...selfTools, ...messagingTools, ...scheduleTools, ...emailTools, ...controlTools, ...skillTools, ...auditTools, ...canvasTools, ...researchTools, ...mcpTools,
];

onConfirm("relay_dm", (app, c) => sendRelay(app, c.user, c.payload));
onConfirm("mcp", (app, c) => callTool(app, c.user, c.payload.server, c.payload.tool, c.payload.args));
onConfirm("post_as", (app, c) => sendAsOwner(app, c.user, c.payload));
onConfirm("post", (app, c) => sendPost(app, c.user, c.payload));
onConfirm("canvas_edit", async (app, c) => {
  const p = c.payload;
  const change = p.op === "delete" ? { operation: "delete", section_id: p.section_id } : { operation: "replace", section_id: p.section_id, document_content: { type: "markdown", markdown: p.markdown } };
  await app.slack.call("canvases.edit", { canvas_id: p.canvas_id, changes: [change] });
  app.store.audit(c.user, "canvas_edit", p.canvas_id);
  return "canvas updated.";
});
onConfirm("github", (app, c) => executeWrite(app, c.user, c.user === app.config.ownerId, c.payload));
onConfirm("command", (app, c) => {
  if (c.user !== app.config.ownerId) throw new Error("owner only");
  return callContext.run({ user: c.user, feature: "sandbox" }, async () => c.payload.folder ? JSON.stringify(await processAction(app,c.payload.folder,"start",c.payload.command)) : executeCommand(app, c.payload.command));
});
onConfirm("self_pr", async (app, c) => {
  if (c.user !== app.config.ownerId) throw new Error("owner only");
  const { fix, title, body } = c.payload;
  const url = await openPr(app, fix, title, body);
  app.store.audit(c.user, "self_fix_pr", url);
  const queued = app.store.get("release:request")?.tree === fix.testedTree;
  return `opened ${url}. ${queued ? "queued for release checks." : "waiting for review."}`;
});
onConfirm("email", (app, c) => sendMail(app, c.payload));
onConfirm("canvas", async (app: App, c) => {
  const p = c.payload;
  const content = { type: "markdown", markdown: p.markdown };
  if (p.op === "create") await app.slack.call("conversations.canvases.create", { channel_id: p.channel, document_content: content, ...(p.title ? { title: cut(p.title, 80) } : {}) });
  else await app.slack.call("canvases.edit", { canvas_id: p.canvas_id, changes: [{ operation: "insert_at_end", document_content: content }] });
  app.store.audit(c.user, "canvas", p.channel);
  return "canvas updated.";
});
onConfirm("emoji", async (app, c) => {
  const { file } = await app.slack.call("files.info", { file: c.payload.file });
  const png = await squarePng(await app.slack.download(file.url_private_download ?? file.url_private, 1_500_000));
  await upload(app, EMOJIBOT, undefined, `${c.payload.names.split(",")[0]}.png`, png, c.payload.names);
  app.store.audit(c.user, "emoji", c.payload.names);
  return "posted to #emojibot. choose “as is” in the thread to finish.";
});
