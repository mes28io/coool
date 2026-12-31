// One reading of a project's book per project however many views show it (Home's tiles and the open book): fetched when
// the first view mounts, again every few seconds while the window is visible (faster while something is landing), and
// right away after a change made here.
import { useEffect } from "react";
import { create } from "zustand";
import { api } from "./backend";
import type { ProjectBook } from "./projectBook";

interface Entry {
  book: ProjectBook | null;
  error: string | null;
}
const useBooks = create<{ by: Record<string, Entry> }>(() => ({ by: {} }));
const inflight = new Map<string, Promise<void>>();

export function putBook(project: string, book: ProjectBook) {
  useBooks.setState((s) => {
    const was = s.by[project];
    const prev = was?.error ? null : was?.book;
    // Unchanged: keep the object, so nothing re-renders.
    return prev && JSON.stringify(prev) === JSON.stringify(book) ? s : { by: { ...s.by, [project]: { book, error: null } } };
  });
}

function load(project: string): Promise<void> {
  const running = inflight.get(project);
  if (running) return running;
  const p = api()
    .projectBook(project)
    .then((b) => putBook(project, b))
    .catch((e) => useBooks.setState((s) => ({ by: { ...s.by, [project]: { book: s.by[project]?.book ?? null, error: String(e instanceof Error ? e.message : e) } } })))
    .finally(() => inflight.delete(project));
  inflight.set(project, p);
  return p;
}

const watchers = new Map<string, { n: number; timer: ReturnType<typeof setTimeout> | null }>();

export function useProjectBook(project: string): Entry | undefined {
  useEffect(() => {
    const w = watchers.get(project) ?? { n: 0, timer: null };
    watchers.set(project, w);
    if (++w.n === 1) {
      const tick = async () => {
        if (document.visibilityState === "visible") await load(project);
        if (watchers.get(project) !== w) return;
        const step = useBooks.getState().by[project]?.book?.landing?.current.step;
        w.timer = setTimeout(tick, step === "checking" || step === "merging" ? 2_000 : 12_000);
      };
      void tick();
    }
    return () => {
      if (--w.n > 0) return;
      if (w.timer) clearTimeout(w.timer);
      watchers.delete(project);
    };
  }, [project]);
  return useBooks((s) => s.by[project]);
}
