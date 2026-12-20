// The pages list above the layer tree: click switches page, double-click renames, "+" adds, the cross deletes (a second
// press confirms when the page holds layers). All through the `page` op, so it is one undo step each.

import { useState } from "react";
import { nextPage } from "../../lib/design/modeRules";
import { setUi } from "../../lib/design/store";
import type { Doc } from "../../lib/design/types";
import { ICheck, IClose, IPlus } from "../icons";
import { cx } from "../primitives";
import type { Actions } from "./actions";
import { fieldBox } from "./ui";

export function Pages({ panelKey, actions, doc, page }: { panelKey: string; actions: Actions; doc: Doc; page: string }) {
  const [renaming, setRenaming] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<string | null>(null);
  const add = () => {
    const p = nextPage(doc.pages);
    void actions.send([{ op: "page", id: p.id, name: p.name }], `Add ${p.name}`).then((ok) => {
      if (!ok) return;
      setUi(panelKey, { page: p.id, selection: [] });
      setRenaming(p.id);
    });
  };
  const del = (id: string) => {
    const p = doc.pages.find((x) => x.id === id);
    if (!p) return;
    if (p.children.length && confirm !== id) return setConfirm(id);
    setConfirm(null);
    void actions.send([{ op: "page", id, delete: true }], `Delete ${p.name}`).then((ok) => ok && id === page && setUi(panelKey, { page: null, selection: [] }));
  };
  return (
    <div className="shrink-0 border-b border-hairline pb-2" data-design-pages-list>
      <div className="flex h-8 items-center justify-between pl-4 pr-3 text-[12px] font-semibold leading-4 text-dim">
        <span>Pages</span>
        <button type="button" title="Add a page" aria-label="Add a page" data-design-page-add onClick={add} className="inline-flex size-6 items-center justify-center rounded-[7px] text-faint outline-none transition-colors duration-150 hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:bg-press">
          <IPlus size={13} />
        </button>
      </div>
      <div className="max-h-[132px] overflow-y-auto">
        {doc.pages.map((p) => {
          const on = p.id === page;
          return renaming === p.id ? (
            <div key={p.id} className="px-3 py-0.5">
              <input
                autoFocus
                defaultValue={p.name}
                aria-label="Page name"
                onFocus={(e) => e.currentTarget.select()}
                onBlur={(e) => {
                  const v = e.currentTarget.value.trim();
                  setRenaming(null);
                  if (v && v !== p.name) void actions.send([{ op: "page", id: p.id, name: v }], `Rename page ${p.name}`);
                }}
                onKeyDown={(e) => {
                  e.stopPropagation();
                  if (e.key === "Enter") e.currentTarget.blur();
                  else if (e.key === "Escape") {
                    e.currentTarget.value = p.name;
                    e.currentTarget.blur();
                  }
                }}
                className={cx(fieldBox, "w-full")}
              />
            </div>
          ) : (
            <div
              key={p.id}
              data-design-page={p.id}
              data-selected={on ? "" : undefined}
              onClick={() => (setConfirm(null), setUi(panelKey, { page: p.id, selection: [] }))}
              onDoubleClick={() => setRenaming(p.id)}
              className={cx("d-primary group flex h-[28px] cursor-default items-center gap-1.5 pl-4 pr-3 transition-colors duration-150", on ? "bg-hover text-fg" : "!font-normal text-dim hover:bg-hover hover:text-fg")}
            >
              {/* The current page fills its whole row; the 16 px column keeps every name aligned. */}
              <span className="inline-flex size-4 shrink-0 items-center justify-center">
                <ICheck size={12} className={cx(on ? "text-fg" : "invisible")} />
              </span>
              <span className="min-w-0 flex-1 truncate">{p.name}</span>
              {doc.pages.length > 1 &&
                (confirm === p.id ? (
                  <button type="button" onClick={(e) => (e.stopPropagation(), del(p.id))} onMouseLeave={() => setConfirm(null)} className="shrink-0 rounded-[5px] px-1.5 text-[11px] font-medium text-[var(--error-text)] hover:bg-hover">
                    Delete {p.children.length} {p.children.length === 1 ? "layer" : "layers"}?
                  </button>
                ) : (
                  <button type="button" title={`Delete ${p.name}`} aria-label={`Delete ${p.name}`} onClick={(e) => (e.stopPropagation(), del(p.id))} className="inline-flex size-5 shrink-0 items-center justify-center rounded-[5px] text-faint opacity-0 outline-none transition-[opacity,background-color,color] duration-150 hover:bg-press hover:text-fg focus-visible:opacity-100 group-hover:opacity-100">
                    <IClose size={10} />
                  </button>
                ))}
            </div>
          );
        })}
      </div>
    </div>
  );
}
