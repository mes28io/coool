// An agent's answer squeezed onto one line (a Jobs card): its Markdown marks say nothing there.

/** "**Done.** See `a.ts`" -> "Done. See a.ts". Only marks that wrap words go, so `a_b`, `2 * 3` and globs stay. */
export function plainLine(text: string): string {
  return text
    .slice(0, 600)
    .replace(/```\w*/g, " ")
    .replace(/^\s*(?:#{1,6}|[-*+]|>)\s+/gm, "")
    .replace(/\[([^\]]+)\]\([^)\s]+\)/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\*\*(?=\S)|(?<=\S)\*\*/g, "")
    .replace(/\s+/g, " ")
    .trim();
}
