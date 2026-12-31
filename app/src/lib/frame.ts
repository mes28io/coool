// One shared frame for streamed updates (CHAT_SPEC "Streaming"): chat batches from the backend, the reveal of
// streamed text and the token counts rising run together in it, about 30 times a second, so a streaming chat is one
// React render and one paint per such frame instead of one per batch (~60 a second) plus one per display frame
// (60 or 120). The page's cost follows this rate (docs/PERF.md "Streaming into an open chat"); the app process's
// wakeups don't much (WebKit's display link runs while anything on the page changes). While the window is hidden (no
// animation frames) a timer runs it instead, so the store stays current.

type Cb = (t: number) => void;

let queue: Cb[] = [];
let raf = 0;
let wait: ReturnType<typeof setTimeout> | null = null;
let fallback: ReturnType<typeof setTimeout> | null = null;
let last = -Infinity;
/** The shortest time between two runs (ms): every 4th frame of a 120 Hz display (8.3 ms apart), every 2nd at 60 Hz. */
let MIN_GAP = 28;
/** The frame asked for after the wait comes up to one display frame later. */
const FRAME_SLACK = 6;
/** The perf scenarios try other rates (selftestPerf.ts perf-chat); returns the one before. */
export function setFrameGap(ms: number): number {
  const was = MIN_GAP;
  MIN_GAP = ms;
  return was;
}
/** The timer that stands in for frames that don't come (hidden window). */
const FALLBACK_MS = 120;

function flush(t: number) {
  if (raf) cancelAnimationFrame(raf);
  raf = 0;
  if (wait) clearTimeout(wait);
  wait = null;
  if (fallback) clearTimeout(fallback);
  fallback = null;
  last = t;
  const list = queue;
  queue = [];
  for (const f of list) f(t);
}

function schedule() {
  if (raf || wait) return;
  // Too soon after the last run: a timer waits the gap out, then one animation frame. Skipping frames instead (as it
  // was) made WebKit work out every running animation of the page in each skipped one: with creatures at work that
  // cost far more than the timer's wakeups (docs/PERF.md "Creatures and the wall").
  const ask = () => {
    wait = null;
    raf = requestAnimationFrame(flush);
  };
  const left = MIN_GAP - FRAME_SLACK - (performance.now() - last);
  if (left > 1) wait = setTimeout(ask, left);
  else ask();
  if (!fallback) fallback = setTimeout(() => flush(performance.now()), FALLBACK_MS);
}

/** Run `f` in the next shared frame. Returns a cancel. */
export function nextFrame(f: Cb): () => void {
  queue.push(f);
  schedule();
  return () => {
    const i = queue.indexOf(f);
    if (i >= 0) queue.splice(i, 1);
  };
}
