// The stand-in number of an ended session (lib/reopen.ts); its own file so a node test can load it.

const ids = new Map<string, number>();

/** The same number for the same session as long as the app runs. Far from the New session sheet's own. */
export function standInId(provider: string, session: string): number {
  const k = `${provider}:${session}`;
  let id = ids.get(k);
  if (id === undefined) ids.set(k, (id = -1000 - ids.size));
  return id;
}

/** The box an ended session's stand-in number belongs to (`ended:<provider>:<session>`). */
export function standInKey(id: number): string | null {
  // The box of a chat about to move to another model (lib/switchModel.ts) is that chat's.
  for (const [k, v] of ids) if (v === id) return /^[a-z]+:move:(.+)$/.exec(k)?.[1] ?? `ended:${k}`;
  return null;
}

/** The boxes drawn for a chat about to move to another model. */
export const movingIds = (key: string): number[] => [...ids].filter(([k]) => k.replace(/^[a-z]+:/, "") === `move:${key}`).map(([, v]) => v);
