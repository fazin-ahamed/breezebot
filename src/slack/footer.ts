// A small "how long, which model" line with thumbs, on answers worth rating.
export function footerBlocks(turnId: string, ms: number, model: string): object[] {
  const secs = ms < 10_000 ? (ms / 1000).toFixed(1) : String(Math.round(ms / 1000));
  return [
    { type: "context", elements: [{ type: "mrkdwn", text: `_${secs}s · ${model.replace(/^gpt-/, "")}_` }] },
    { type: "context_actions", elements: [{
      type: "feedback_buttons", action_id: "breezy_rate",
      positive_button: { text: { type: "plain_text", text: "good" }, value: `up:${turnId}` },
      negative_button: { text: { type: "plain_text", text: "bad" }, value: `down:${turnId}` },
    }] },
  ];
}
