// CHAT_SPEC "Effort": how hard the chat's model thinks, and Claude Code's ultracode.

export interface Effort {
  level: string | null;
  levels: string[];
  ultracode: boolean | null;
}

const LEVEL: Record<string, { label: string; hint: string }> = {
  minimal: { label: "Minimal", hint: "Almost no thinking, the fastest" },
  low: { label: "Low", hint: "Quick answers, uses the least" },
  medium: { label: "Medium", hint: "Everyday work" },
  high: { label: "High", hint: "Harder problems" },
  xhigh: { label: "Extra high", hint: "Deep thinking, slower" },
  max: { label: "Max", hint: "The hardest problems, uses the most" },
  ultra: { label: "Ultra", hint: "Max, and it starts helpers by itself" },
};

/** A level this coool doesn't know yet still shows, by its own name. */
export const effortLabel = (l: string) => LEVEL[l]?.label ?? l.charAt(0).toUpperCase() + l.slice(1);
export const effortHint = (l: string) => LEVEL[l]?.hint ?? "";

/** The composer's chip; null: nothing to choose, no chip. */
export function effortChip(e: Effort | null): string | null {
  if (!e || (!e.levels.length && e.ultracode === null)) return null;
  const l = e.level ? effortLabel(e.level) : "Effort";
  return e.ultracode ? `${l} · Ultracode` : l;
}
