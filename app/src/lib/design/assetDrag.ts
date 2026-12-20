// When an asset's pointer drag is over without a drop (components/design/Assets.tsx dragAsset). A drop only counts for a
// real pointerup; everything else (window blur, pointercancel, lostpointercapture, Esc, a move with no button held,
// which is what a release outside the window looks like) cancels, so no ghost is left behind and nothing is inserted.

export type DragEnd = { type: string; key?: string; buttons?: number };

/** Whether this event ends the drag by cancelling it (null: it doesn't end the drag at all). */
export function dragEndKind(e: DragEnd): "drop" | "cancel" | null {
  switch (e.type) {
    case "pointerup":
      return "drop";
    case "pointercancel":
    case "lostpointercapture":
    case "blur":
      return "cancel";
    case "keydown":
      return e.key === "Escape" ? "cancel" : null;
    case "pointermove":
      return e.buttons === 0 ? "cancel" : null;
    default:
      return null;
  }
}
