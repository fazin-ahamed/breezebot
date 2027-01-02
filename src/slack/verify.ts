import { createHmac, timingSafeEqual } from "node:crypto";

// Slack signs every request; anything older than five minutes is a replay.
export function verifySlack(secret: string, timestamp: string | null, signature: string | null, body: string, nowMs = Date.now()): boolean {
  if (!secret || !timestamp || !signature) return false;
  const ts = Number(timestamp);
  if (!Number.isFinite(ts) || Math.abs(nowMs / 1000 - ts) > 300) return false;
  const expected = `v0=${createHmac("sha256", secret).update(`v0:${timestamp}:${body}`).digest("hex")}`;
  const a = Buffer.from(expected);
  const b = Buffer.from(signature);
  return a.length === b.length && timingSafeEqual(a, b);
}
