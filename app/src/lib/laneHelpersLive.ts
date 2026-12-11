// The lane helpers as the UI holds them (lib/laneHelpers.ts): read from the backend while anything shows them, more
// often while one runs. A backend without lane helpers (an older build) leaves the list empty.

import { useEffect } from "react";
import { create } from "zustand";
import { api } from "./backend";
import { useStore } from "../store";
import type { LaneHelperRow } from "./laneHelpers";

export const useLaneHelpers = create<{ rows: LaneHelperRow[] }>(() => ({ rows: [] }));

/** Every this often while one runs; else every slow tick. */
const FAST_MS = 1200;
const SLOW_MS = 5000;

let users = 0;
let timer: ReturnType<typeof setTimeout> | null = null;
let last = "";

let reading = false;

async function tick() {
  timer = null;
  const read = api().laneHelpers;
  if (!read || reading) return;
  reading = true;
  try {
    const rows = await read();
    const json = JSON.stringify(rows);
    if (json !== last) {
      last = json;
      useLaneHelpers.setState({ rows });
    }
  } catch {
    // Not in this build, or the app is quitting: try again later.
  }
  reading = false;
  if (users > 0 && !timer) timer = setTimeout(tick, useLaneHelpers.getState().rows.some((r) => r.state === "running") ? FAST_MS : SLOW_MS);
}

/** Reads now (after a stop, say) instead of at the next tick. */
export function refreshLaneHelpers() {
  if (timer) clearTimeout(timer);
  void tick();
}

/** Stops a lane helper (its whole process group), says so when it can't, and reads the list again. */
export async function stopLaneHelper(id: number): Promise<void> {
  try {
    const stop = api().laneHelperStop;
    if (!stop) throw new Error("this build can't stop lane helpers");
    await stop(id);
  } catch (err) {
    useStore.getState().toast(`Couldn't stop the helper: ${err instanceof Error ? err.message : String(err)}`, "error");
  }
  refreshLaneHelpers();
}

/** Keeps the list read while the caller is mounted; returns every lane helper. */
export function useLaneRows(): LaneHelperRow[] {
  useEffect(() => {
    users++;
    if (users === 1 && !timer) void tick();
    return () => {
      users--;
      if (users === 0 && timer) {
        clearTimeout(timer);
        timer = null;
      }
    };
  }, []);
  return useLaneHelpers((s) => s.rows);
}
