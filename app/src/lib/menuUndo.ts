// The Edit menu's Undo and Redo (⌘Z, ⇧⌘Z) are the menu's before the page sees the key (lib.rs `build_menu`). A surface
// with its own history (Design mode) claims them here while it is showing; whatever no claimer takes goes on to the
// triage undo and then back to the native one (a text field's).

type Claim = (redo: boolean) => boolean;
const claims = new Set<Claim>();

/** Registers a claimer; it returns true when it took the undo (or redo). Returns the unregister function. */
export function claimMenuUndo(f: Claim): () => void {
  claims.add(f);
  return () => {
    claims.delete(f);
  };
}

/** Offers the menu's undo or redo to the claimers, newest first; true when one took it. */
export function offerMenuUndo(redo: boolean): boolean {
  for (const f of [...claims].reverse()) if (f(redo)) return true;
  return false;
}
