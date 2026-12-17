import { absOf, subtree } from "./doc.ts";
import type { Box } from "./geometry.ts";
import type { Doc, Link, Page, Transition } from "./types.ts";

export function linksAt(doc: Doc, frameId: string): { id: string; box: Box; links: Link[] }[] {
  const frame = doc.nodes[frameId];
  if (frame?.type !== "frame") return [];
  const origin = absOf(doc, frameId);
  return subtree(doc, frameId).flatMap((id) => {
    const { w, h, links } = doc.nodes[id];
    if (!links?.length) return [];
    const { x, y } = absOf(doc, id);
    return [{ id, box: { x: x - origin.x, y: y - origin.y, w, h }, links }];
  });
}

export function startFrame(doc: Doc, page: Page): string | null {
  const isFrame = (id: string) => doc.nodes[id]?.type === "frame";
  if (page.start && page.children.includes(page.start) && isFrame(page.start)) return page.start;
  return page.children.find(isFrame) ?? null;
}

export function follow(history: readonly string[], link: Link): string[] {
  if (link.to === "back") return history.slice(0, Math.max(1, history.length - 1));
  return [...history, link.to];
}

/** x is the displacement on the transition axis (vertical for slide-up and slide-down). */
export function transitionFrames(transition: Transition, progress: number, w: number) {
  const t = Math.max(0, Math.min(1, progress));
  const from = { x: 0, opacity: 1 }, to = { x: 0, opacity: 1 };
  if (transition === "instant") from.opacity = 0;
  else if (transition === "dissolve") {
    from.opacity = 1 - t;
    to.opacity = t;
  } else {
    const direction = transition.endsWith("left") || transition.endsWith("up") ? 1 : -1;
    to.x = direction * (1 - t) * w || 0;
    if (transition.startsWith("push")) from.x = -direction * t * w || 0;
  }
  return { from, to };
}

export function ease(name: Link["easing"], t: number): number {
  t = Math.max(0, Math.min(1, t));
  switch (name) {
    case "ease-out": return 1 - (1 - t) ** 3;
    case "ease-in": return t ** 3;
    case "ease-in-out": return t < 0.5 ? 4 * t ** 3 : 1 - 4 * (1 - t) ** 3;
    case "spring": return 1 - (1 - t) * Math.exp(-6 * t) * Math.cos(12 * t);
    default: return t;
  }
}
