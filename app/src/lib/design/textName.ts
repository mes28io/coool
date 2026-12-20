// A text layer is named by what it says (as design tools do), until the person names it themselves: a default name
// ("Text", "Text 3") or the name its old words gave it follows the new words.

const MAX = 40;

/** The name words give a text layer: the first non-empty line, trimmed, at most 40 characters. */
export function nameFromText(text: string): string {
  const line = text.split(/\r?\n/).map((l) => l.trim()).find(Boolean) ?? "";
  const one = line.replace(/\s+/g, " ");
  return one.length > MAX ? `${one.slice(0, MAX - 1).trimEnd()}…` : one;
}

/** The new name for a text layer whose words change from `before` to `after`, or null to keep its name. */
export function autoTextName(name: string | undefined, before: string, after: string): string | null {
  const cur = (name ?? "").trim();
  const auto = !cur || /^Text( \d+)?$/.test(cur) || cur === nameFromText(before);
  if (!auto) return null;
  const next = nameFromText(after);
  return next && next !== cur ? next : null;
}
