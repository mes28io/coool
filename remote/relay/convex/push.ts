// The delivery's reads and writes (apns.ts runs in Node and has no database of its own). Internal: no client can
// call these.

import { v } from "convex/values";
import { internalMutation, internalQuery } from "./_generated/server";

export const target = internalQuery({
  args: { id: v.id("pushTokens") },
  handler: async (ctx, a) => {
    const t = await ctx.db.get(a.id);
    return t && t.token !== "" ? { token: t.token, env: t.env } : null;
  },
});

/** Apple says this token is gone (since `at`, for a 410): forgotten, unless the phone has registered another, or the
 * same one again, since. */
export const gone = internalMutation({
  args: { id: v.id("pushTokens"), token: v.string(), at: v.optional(v.number()) },
  handler: async (ctx, a) => {
    const t = await ctx.db.get(a.id);
    if (t && t.token === a.token && (a.at === undefined || t.createdAt <= a.at)) await ctx.db.patch(t._id, { token: "" });
  },
});
