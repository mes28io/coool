// What a creature's face and badge say (components/CellMark.tsx), decided in one place: every list, tab, header and
// card asks here, so the same chat or job never shows two different states. Pure rules, unit-tested.

/** working: acts out what the agent does. needs: eyes wide and a paw up. new: it answered and you haven't looked.
 *  waiting: awake, nothing to do. done / failed: how a job ended. asleep: ended or stopped. */
export type MarkMood = "working" | "needs" | "new" | "waiting" | "asleep" | "done" | "failed";

/** Every state: its word, its badge in the corner (none: the face says it), and which wins when several are shown as
 *  one (a project with many chats): what asks for you first, then what moves, then news, down to what is over. */
export const STATES: Record<MarkMood, { word: string; badge: "needs" | "new" | "done" | "failed" | null; rank: number }> = {
  needs: { word: "needs you", badge: "needs", rank: 0 },
  failed: { word: "failed", badge: "failed", rank: 1 },
  working: { word: "working", badge: null, rank: 2 },
  new: { word: "new", badge: "new", rank: 3 },
  done: { word: "finished", badge: "done", rank: 4 },
  waiting: { word: "waiting", badge: null, rank: 5 },
  asleep: { word: "ended", badge: null, rank: 6 },
};

/**
 * A chat's state. `status` is its attention status ("needs", "busy", "starting", "idle", "ended" or none). An answer
 * you haven't looked at is "new"; where you are looking at it (`seen`: its own header) or it is kept `awake`, it waits.
 */
export function chatMood({ status, needs, seen, awake }: { status?: string | null; needs?: boolean; seen?: boolean; awake?: boolean }): MarkMood {
  if (needs || status === "needs") return "needs";
  if (status === "busy" || status === "starting") return "working";
  if (status === "idle") return seen ? "waiting" : "new";
  if (status === "ended") return awake ? "waiting" : "asleep";
  return seen || awake ? "waiting" : "asleep";
}

/** A job's or sub-agent's state: it runs, asks, or has ended ("failed", "stopped" or "quiet": asleep; else finished). */
export function jobMood({ running, needs, end }: { running?: boolean; needs?: boolean; end?: string | null }): MarkMood {
  if (needs) return "needs";
  if (running) return "working";
  return end === "failed" ? "failed" : end === "stopped" || end === "quiet" ? "asleep" : "done";
}

/** Several states shown as one creature (a project's chats): the one that matters most; none is asleep. */
export function topMood(moods: readonly MarkMood[]): MarkMood {
  return moods.reduce<MarkMood>((a, b) => (STATES[b].rank < STATES[a].rank ? b : a), "asleep");
}
