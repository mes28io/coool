// How an Undo rewind's result reads as a toast: files left as they are because the person changed them since are a
// safe, partial result (neutral); red is for an Undo that failed or put nothing back.

import type { RewindApplied } from "./rewindRules";

export function undoTone(r: Pick<RewindApplied, "ok" | "written" | "trashed" | "refused" | "failed">): "info" | "error" {
  if (r.ok) return "info";
  const done = r.written.length + r.trashed.length > 0;
  return done && !(r.failed?.length ?? 0) && r.refused.length > 0 ? "info" : "error";
}
