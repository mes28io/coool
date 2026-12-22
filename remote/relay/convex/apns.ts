"use node";
// Delivery to Apple's push service (docs/REMOTE.md "Push notifications"): HTTP/2 (which is why this runs in Node),
// token authentication with the key in this deployment's environment variables:
//   APNS_KEY_P8 (the .p8 file's text), APNS_KEY_ID, APNS_TEAM_ID, and optionally APNS_TOPIC (another bundle id).
// The key, the tokens made from it and the device tokens are never logged or returned.

import http2 from "node:http2";
import { createPrivateKey } from "node:crypto";
import { p256 } from "@noble/curves/nist.js";
import { v } from "convex/values";
import { internal } from "./_generated/api";
import { internalAction } from "./_generated/server";

const TOPIC = "sh.coool.remote";
/** Where each kind of token is served; the tests point these at a local stand-in. */
export const HOSTS = { sandbox: "https://api.sandbox.push.apple.com", production: "https://api.push.apple.com" };
const TIMEOUT_MS = 10_000;
/** Apple wants a provider token no older than an hour and not changed more than every 20 minutes. */
const JWT_MS = 40 * 60_000;

type Kind = "need" | "done";

/** The whole notification. The text is one of two fixed ones; `c` is the chat's opaque id. */
export function payload(kind: Kind, chat: string) {
  return { aps: { alert: { body: kind === "need" ? "A chat needs you" : "A chat finished" }, sound: "default" }, ...(chat ? { c: chat } : {}) };
}

/** The .p8's private scalar. Also takes the text with its line breaks written as \n, as some shells store it. */
function scalar(p8: string): Uint8Array {
  const jwk = createPrivateKey(p8.replace(/\\n/g, "\n").trim() + "\n").export({ format: "jwk" });
  if (jwk.crv !== "P-256" || !jwk.d) throw new Error("not a P-256 key");
  return Buffer.from(jwk.d, "base64url");
}

/**
 * The provider token (ES256). Its time is rounded down to 40 minutes and the signature is deterministic (RFC 6979),
 * so every run in that window makes the same token: Apple refuses ones that change often, and nothing is stored.
 */
export function providerToken(p8: string, keyId: string, teamId: string, now: number): string {
  const part = (o: object) => Buffer.from(JSON.stringify(o)).toString("base64url");
  const head = `${part({ alg: "ES256", kid: keyId })}.${part({ iss: teamId, iat: Math.floor((now - (now % JWT_MS)) / 1000) })}`;
  return `${head}.${Buffer.from(p256.sign(Buffer.from(head), scalar(p8))).toString("base64url")}`;
}

export interface ApnsAnswer {
  status: number;
  reason: string;
  /** With a 410: since when the token has been gone. */
  timestamp?: number;
}

function post(origin: string, headers: Record<string, string>, body: string): Promise<ApnsAnswer> {
  return new Promise((resolve, reject) => {
    const s = http2.connect(origin);
    const end = (f: () => void) => {
      clearTimeout(timer);
      s.destroy();
      f();
    };
    const timer = setTimeout(() => end(() => reject(new Error("timeout"))), TIMEOUT_MS);
    s.on("error", (e) => end(() => reject(e)));
    const r = s.request({ ":method": "POST", ...headers });
    let status = 0;
    let text = "";
    r.setEncoding("utf8");
    r.on("response", (h) => (status = Number(h[":status"])));
    r.on("data", (d) => (text += d));
    r.on("error", (e) => end(() => reject(e)));
    r.on("end", () =>
      end(() => {
        let j: { reason?: unknown; timestamp?: unknown } = {};
        try {
          j = JSON.parse(text);
        } catch {
          // An empty body is a success.
        }
        resolve({ status, reason: typeof j.reason === "string" ? j.reason : "", timestamp: typeof j.timestamp === "number" ? j.timestamp : undefined });
      }),
    );
    r.end(body);
  });
}

export const deliver = internalAction({
  args: { id: v.id("pushTokens"), kind: v.union(v.literal("need"), v.literal("done")), chat: v.string(), attempt: v.number() },
  handler: async (ctx, a) => {
    const { APNS_KEY_P8, APNS_KEY_ID, APNS_TEAM_ID, APNS_TOPIC } = process.env;
    if (!APNS_KEY_P8 || !APNS_KEY_ID || !APNS_TEAM_ID) return "unavailable";
    // Read now: turned off or revoked since it was asked for sends nothing.
    const t = await ctx.runQuery(internal.push.target, { id: a.id });
    if (!t) return "off";
    const now = Date.now();
    let auth: string;
    try {
      auth = providerToken(APNS_KEY_P8, APNS_KEY_ID, APNS_TEAM_ID, now);
    } catch {
      console.error("push: APNS_KEY_P8 is not a readable .p8 key");
      return "failed";
    }
    let r: ApnsAnswer;
    try {
      r = await post(
        HOSTS[t.env],
        {
          ":path": `/3/device/${t.token}`,
          authorization: `bearer ${auth}`,
          "apns-topic": APNS_TOPIC || TOPIC,
          "apns-push-type": "alert",
          "apns-priority": a.kind === "need" ? "10" : "5",
          "apns-expiration": String(Math.floor(now / 1000) + 3600),
          // A chat's newer notification takes the place of its last one.
          ...(a.chat ? { "apns-collapse-id": a.chat } : {}),
        },
        JSON.stringify(payload(a.kind, a.chat)),
      );
    } catch {
      r = { status: 0, reason: "unreachable" };
    }
    if (r.status === 200) return "sent";
    if (r.status === 410 || r.reason === "BadDeviceToken") {
      await ctx.runMutation(internal.push.gone, { id: a.id, token: t.token, at: r.status === 410 ? r.timestamp : undefined });
      return "gone";
    }
    if ((r.status === 0 || r.status === 429 || r.status >= 500) && a.attempt < 1) {
      await ctx.scheduler.runAfter(30_000, internal.apns.deliver, { ...a, attempt: a.attempt + 1 });
      return "retry";
    }
    // Apple's own word for what is wrong here (a bad key id, an expired key, APNS_TOPIC naming another app: the phone's
    // token is good and stays): no token, key or id in it.
    console.error(`push: Apple answered ${r.status} ${r.reason.replace(/[^A-Za-z]/g, "").slice(0, 40)}`);
    return "failed";
  },
});
