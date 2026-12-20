// Keyboard-shortcut sheet for Design mode: a calm modal card over the canvas area.
import { useEffect, useState } from "react";
import { IClose } from "../icons";

export type ShortcutRow = {
  label: string;
  /** One cap per entry. */
  keys: string[];
  /** Alternative binding, shown after "or". */
  alt?: string[];
  /** Small grey note after the label. */
  hint?: string;
};
export type ShortcutGroup = { title: string; rows: ShortcutRow[] };

const r = (label: string, keys: string[], extra?: Partial<ShortcutRow>): ShortcutRow => ({ label, keys, ...extra });

export const SHORTCUT_GROUPS: ShortcutGroup[] = [
  {
    title: "Tools",
    rows: [
      r("Move", ["V"]),
      r("Hand", ["H"], { alt: ["Space"], hint: "hold" }),
      r("Scale", ["K"]),
      r("Frame", ["F"]),
      r("Slice", ["S"]),
      r("Rectangle", ["R"]),
      r("Ellipse", ["O"]),
      r("Line", ["L"]),
      r("Pen", ["P"]),
      r("Pencil", ["⇧", "P"]),
      r("Text", ["T"]),
      r("Image", ["⇧", "⌘", "K"]),
      r("Comment", ["C"]),
      r("Pin", ["I"]),
    ],
  },
  {
    title: "Edit",
    rows: [
      r("Undo", ["⌘", "Z"]),
      r("Redo", ["⇧", "⌘", "Z"]),
      r("Copy", ["⌘", "C"]),
      r("Paste", ["⌘", "V"]),
      r("Duplicate", ["⌘", "D"]),
      r("Delete", ["⌫"]),
      r("Select all", ["⌘", "A"]),
      r("Group", ["⌘", "G"]),
      r("Ungroup", ["⇧", "⌘", "G"]),
      r("Create component", ["⌥", "⌘", "K"]),
      r("Auto-layout", ["⇧", "A"]),
      r("Flatten", ["⌘", "E"]),
      r("Bring forward", ["⌘", "]"]),
      r("Send backward", ["⌘", "["]),
    ],
  },
  {
    title: "Selection",
    rows: [
      r("Select children", ["↩"]),
      r("Select parent", ["⇧", "↩"]),
      r("Next sibling", ["⇥"]),
      r("Previous sibling", ["⇧", "⇥"]),
      r("Deselect", ["Esc"]),
      r("Nudge", ["←", "↑", "→", "↓"], { hint: "1 px, ⇧ 10 px" }),
      r("Hide / show", ["⇧", "⌘", "H"]),
      r("Lock / unlock", ["⇧", "⌘", "L"]),
      r("Fold all layers", ["⌥", "L"]),
      r("Boolean", ["⌥", "⇧", "U/S/I/X"], { hint: "union, subtract, intersect, exclude" }),
    ],
  },
  {
    title: "View",
    rows: [
      r("Zoom in", ["⌘", "+"]),
      r("Zoom out", ["⌘", "−"]),
      r("Zoom to fit", ["⇧", "1"]),
      r("Zoom to selection", ["⇧", "2"]),
      r("100 %", ["⇧", "0"]),
      r("Rulers", ["⇧", "R"]),
      r("Pixel grid", ["⌘", "'"]),
      r("Minimap", ["⌥", "M"]),
      r("Left panel", ["⌘", "\\"]),
      r("Present", ["⌘", "↩"]),
      r("This sheet", ["?"]),
    ],
  },
];

function Caps({ keys }: { keys: string[] }) {
  return (
    <span className="inline-flex items-center gap-[2px]">
      {keys.map((k, i) => (
        <kbd
          key={i}
          className="inline-flex h-[18px] min-w-[18px] items-center justify-center rounded-[5px] bg-[color-mix(in_oklab,var(--text)_7%,transparent)] px-1 font-sans text-[11px] text-fg/80"
        >
          {k}
        </kbd>
      ))}
    </span>
  );
}

export function ShortcutSheet({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [shown, setShown] = useState(false);

  useEffect(() => {
    if (!open) {
      setShown(false);
      return;
    }
    const id = requestAnimationFrame(() => setShown(true));
    return () => cancelAnimationFrame(id);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      e.preventDefault();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, onClose]);

  if (!open) return null;

  return (
    <div
      className={`absolute inset-0 z-50 flex items-center justify-center bg-[color-mix(in_oklab,var(--bg)_40%,transparent)] p-6 motion-safe:transition-opacity motion-safe:duration-150 ${shown ? "opacity-100" : "opacity-0"}`}
      onPointerDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-label="Keyboard shortcuts"
        data-design-shortcuts
        className={`flex max-h-[80%] w-[640px] max-w-full flex-col overflow-hidden rounded-[16px] border border-line bg-raised shadow-pop motion-safe:transition-[transform,opacity] motion-safe:duration-150 ${shown ? "scale-100 opacity-100" : "scale-[0.97] opacity-0"}`}
      >
        <div className="flex items-center justify-between px-4 pb-1 pt-3">
          <h2 className="text-[13px] font-semibold text-fg">Keyboard shortcuts</h2>
          <button
            type="button"
            aria-label="Close"
            onClick={onClose}
            className="flex h-6 w-6 items-center justify-center rounded-full text-faint transition-colors hover:bg-[color-mix(in_oklab,var(--text)_7%,transparent)] hover:text-fg"
          >
            <IClose className="h-3.5 w-3.5" />
          </button>
        </div>
        <div className="grid grid-cols-3 gap-x-6 overflow-y-auto px-4 pb-4 pt-2">
          {columns().map((col, ci) => (
            <div key={ci} className="flex min-w-0 flex-col gap-4">
              {col.map((g) => (
                <section key={g.title}>
                  <h3 className="mb-1 text-[11.5px] font-medium text-faint">{g.title}</h3>
                  {g.rows.map((row) => (
                    <div key={row.label} className="flex h-[26px] items-center justify-between gap-2 text-[12px] text-fg">
                      <span className="min-w-0 truncate" title={row.hint ? `${row.label}: ${row.hint}` : row.label}>
                        {row.label}
                      </span>
                      <span className="flex shrink-0 items-center gap-1.5">
                        <Caps keys={row.keys} />
                        {row.alt && (
                          <>
                            <span className="text-[11px] text-faint">or</span>
                            <Caps keys={row.alt} />
                          </>
                        )}
                      </span>
                    </div>
                  ))}
                </section>
              ))}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}

/** Four groups in three columns: Tools | Edit | Selection + View. */
function columns(): ShortcutGroup[][] {
  const [tools, edit, selection, view] = SHORTCUT_GROUPS;
  return [[tools], [edit], [selection, view]];
}
