// The 3D safety judge as the person sees it (APP_SPEC "3D safety"; the judge itself is Rust, app/src-tauri/src/view3d/).
// Pure: unit-tested in view3dJudge.test.ts.
//
// Nobody is asked: a script that doesn't pass is blocked and the agent is told why.
// - The check line the judge appends to every execute_python result, which the row shows in words.
// - The toast: once per chat per kind of event.

/** What the judge decided about one execute_python call. */
export type JudgeCheck = { kind: "scene" } | { kind: "checked" | "blocked"; why: string };

const LINE = /\[coool-3d-check:\s*([^\]\n]*?)\s*\]/gi;

/** The check line in a tool result (the last one, tolerant of spacing and case), or null. */
export function parseJudgeCheck(output: string | undefined | null): JudgeCheck | null {
  if (!output || !output.toLowerCase().includes("coool-3d-check")) return null;
  let last: string | null = null;
  for (const m of output.matchAll(LINE)) last = m[1];
  if (last === null) return null;
  if (/^scene$/i.test(last)) return { kind: "scene" };
  const m = /^(checked|blocked)\s*:\s*(.*)$/i.exec(last);
  if (!m) return null;
  return { kind: m[1].toLowerCase() as "checked" | "blocked", why: m[2].trim() };
}

/** The result text without its check line (the person sees the verdict in the row, not the bracket line). */
export function stripJudgeCheck(output: string): string {
  if (!output.toLowerCase().includes("coool-3d-check")) return output;
  return output
    .replace(/^[ \t]*\[coool-3d-check:[^\]\n]*\][ \t]*(\r?\n|$)/gim, "")
    .replace(/[ \t]*\[coool-3d-check:[^\]\n]*\]/gi, "")
    .replace(/\s+$/, "");
}

/** The verdict in a few words: "scene only", "checked: downloads a texture", "would read ~/.ssh". */
export function judgeWords(c: JudgeCheck): string {
  if (c.kind === "scene") return "scene only";
  if (!c.why) return c.kind === "checked" ? "checked" : "blocked";
  return c.kind === "checked" ? `checked: ${c.why}` : c.why;
}

/**
 * Whether a `view3d-judge` event should show a toast: the first of its kind in that chat only. `seen` is the set of
 * "chat:kind" already shown; it is updated when this returns true.
 */
export function judgeToastFirst(seen: Set<string>, chat: number, kind: string): boolean {
  const k = `${chat}:${kind}`;
  if (seen.has(k)) return false;
  seen.add(k);
  return true;
}
