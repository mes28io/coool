// The inspector's Prototype tab (APP_SPEC "Prototype"): the page's starting frame, and the selected layer's links
// (trigger, destination frame or Back, transition, duration, easing). Links are written with `update` carrying the
// whole `links` list, so each edit is one undo step; the start frame goes through the `page` op.

import type { ReactNode } from "react";
import { addLink, brokenLinks, defaultDestination, linksValue, newLink, patchLink, removeLink, topFrames, TRANSITION_LABEL, TRANSITIONS, TRIGGERS, EASINGS } from "../../lib/design/protoRules";
import { startFrame } from "../../lib/design/present";
import type { Doc, Link } from "../../lib/design/types";
import { ICaret, IClose, IPlay, IPlus } from "../icons";
import { cx } from "../primitives";
import type { Actions } from "./actions";
import { fieldBox, NumField } from "./ui";

const label = (doc: Doc, id: string) => doc.nodes[id]?.name || id;

function Sel({ value, options, onChange, title, data, className }: { value: string; options: { value: string; label: string }[]; onChange: (v: string) => void; title: string; data?: Record<string, string | boolean> ; className?: string }) {
  return (
    <span className={cx("relative inline-flex min-w-0", className)}>
      <select
        value={value}
        title={title}
        aria-label={title}
        {...data}
        onChange={(e) => onChange(e.target.value)}
        onKeyDown={(e) => e.stopPropagation()}
        className={cx(fieldBox, "w-full cursor-default appearance-none truncate pr-6")}
      >
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
      <ICaret size={12} className="pointer-events-none absolute right-1.5 top-1/2 -translate-y-1/2 text-faint" />
    </span>
  );
}

const Field = ({ name, children, className }: { name: string; children: ReactNode; className?: string }) => (
  <label className={cx("flex min-w-0 flex-col gap-1", className)}>
    <span className="text-[10.5px] font-medium text-faint">{name}</span>
    {children}
  </label>
);

export function PrototypePanel({ actions, doc, page, selection, onPresent }: { actions: Actions; doc: Doc; page: string; selection: string[]; onPresent: () => void }) {
  const pg = doc.pages.find((p) => p.id === page);
  const frames = topFrames(doc, pg);
  const start = pg ? startFrame(doc, pg) : null;
  const id = selection.length === 1 ? selection[0] : null;
  const node = id ? doc.nodes[id] : null;
  const links = node?.links ?? [];
  const broken = new Set(brokenLinks(doc, links));
  const dest = id ? defaultDestination(doc, pg, id) : null;

  const write = (next: Link[], what: string) => (id ? actions.update([id], { links: linksValue(next) }, what) : Promise.resolve(false));
  const setStart = (v: string) => actions.send([{ op: "page", id: page, start: v || null }], "Set starting frame");

  const toOptions = [...frames.map((f) => ({ value: f, label: label(doc, f) })), { value: "back", label: "Back" }];

  return (
    <div className="flex h-full flex-col overflow-y-auto px-3 pb-4 pt-3" data-design-prototype>
      <section className="mb-4">
        <h3 className="mb-1.5 text-[11px] font-medium text-dim">Starting frame</h3>
        {frames.length ? (
          <>
            <Sel
              value={pg?.start && frames.includes(pg.start) ? pg.start : ""}
              onChange={setStart}
              title="Starting frame"
              data={{ "data-proto-start": true }}
              className="w-full"
              options={[{ value: "", label: start ? `Automatic (${label(doc, start)})` : "Automatic" }, ...frames.map((f) => ({ value: f, label: label(doc, f) }))]}
            />
            <p className="mt-1.5 text-[11px] leading-snug text-faint">Present opens here, unless a frame is selected.</p>
          </>
        ) : (
          <p className="text-small leading-snug text-faint">This page has no frames yet. Draw a frame with F, then connect frames into a flow.</p>
        )}
        <button
          type="button"
          disabled={!frames.length}
          onClick={onPresent}
          data-proto-play
          className="mt-2 inline-flex h-7 w-full items-center justify-center gap-1.5 rounded-[8px] bg-[color-mix(in_oklab,var(--text)_7%,transparent)] text-[12px] font-medium text-fg outline-none transition-[background-color,opacity] duration-150 hover:bg-[color-mix(in_oklab,var(--text)_11%,transparent)] focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:bg-press disabled:opacity-40 disabled:hover:bg-[color-mix(in_oklab,var(--text)_7%,transparent)]"
        >
          <IPlay size={11} /> Play prototype <span className="text-faint">⌘↩</span>
        </button>
      </section>

      <section data-proto-links>
        <div className="mb-1.5 flex items-center justify-between">
          <h3 className="text-[11px] font-medium text-dim">{node ? `Links on ${label(doc, id!)}` : "Links"}</h3>
          {node && links.length > 0 && (
            <button
              type="button"
              disabled={!dest}
              title={dest ? "Add a link" : "Add another frame to link to"}
              aria-label="Add a link"
              data-proto-link-add
              onClick={() => dest && void write(addLink(links, newLink(dest)), "Add link")}
              className="inline-flex size-6 items-center justify-center rounded-[6px] text-dim outline-none transition-colors duration-150 hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:bg-press disabled:opacity-40 disabled:hover:bg-transparent"
            >
              <IPlus size={13} />
            </button>
          )}
        </div>

        {!node && (
          <p className="text-small leading-snug text-faint">
            {selection.length > 1 ? "Select one layer to edit its links." : "Select a button, a card or any layer to make it a hotspot. Drag the round handle on its right edge onto a frame to link it."}
          </p>
        )}

        {node && links.length === 0 && (
          <div className="flex flex-col items-start gap-2 rounded-[10px] border border-dashed border-hairline px-3 py-3" data-proto-empty>
            <p className="text-small leading-snug text-dim">
              Nothing happens when someone clicks {label(doc, id!)}. Link it to a frame, or drag the handle on its right edge onto one.
            </p>
            <button
              type="button"
              disabled={!dest}
              onClick={() => dest && void write(addLink(links, newLink(dest)), "Add link")}
              data-proto-link-add
              className="inline-flex h-7 items-center gap-1.5 rounded-[8px] bg-fg px-3 text-[12px] font-medium text-bg outline-none transition-opacity duration-150 hover:opacity-85 focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:scale-[0.98] disabled:opacity-40"
            >
              <IPlus size={12} /> Add link
            </button>
            {!dest && <p className="text-[11px] leading-snug text-faint">Add another frame first: a link needs somewhere to go.</p>}
          </div>
        )}

        <div className="flex flex-col gap-2">
          {links.map((l, i) => (
            <div key={i} className="rounded-[10px] border border-hairline p-2" data-proto-link={i}>
              <div className="mb-1.5 flex items-center justify-between">
                <span className="text-[11px] font-medium text-dim">Link {i + 1}</span>
                <button
                  type="button"
                  title="Remove this link"
                  aria-label="Remove this link"
                  data-proto-link-remove
                  onClick={() => void write(removeLink(links, i), "Remove link")}
                  className="inline-flex size-5 items-center justify-center rounded-[5px] text-faint outline-none transition-colors duration-150 hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]"
                >
                  <IClose size={10} />
                </button>
              </div>
              <div className="grid grid-cols-2 gap-x-2 gap-y-2">
                <Field name="When">
                  <Sel value={l.trigger} title="Trigger" onChange={(v) => void write(patchLink(links, i, { trigger: v as Link["trigger"] }), "Edit link")} options={TRIGGERS.map((t) => ({ value: t, label: t === "click" ? "On click" : t === "hover" ? "On hover" : "On drag" }))} />
                </Field>
                <Field name="Go to">
                  <Sel
                    value={l.to}
                    title="Destination frame"
                    onChange={(v) => void write(patchLink(links, i, { to: v }), "Edit link")}
                    options={broken.has(i) ? [{ value: l.to, label: `${l.to} (missing)` }, ...toOptions] : toOptions}
                    data={{ "data-proto-to": true }}
                  />
                </Field>
                <Field name="Animation" className="col-span-2">
                  <Sel value={l.transition} title="Transition" onChange={(v) => void write(patchLink(links, i, { transition: v as Link["transition"] }), "Edit link")} options={TRANSITIONS.map((t) => ({ value: t, label: TRANSITION_LABEL[t] }))} />
                </Field>
                {l.transition !== "instant" && (
                  <>
                    <Field name="Duration">
                      <NumField value={l.duration} min={0} max={10000} step={50} suffix="ms" title="Duration in milliseconds" onCommit={(n) => void write(patchLink(links, i, { duration: n }), "Edit link")} />
                    </Field>
                    <Field name="Easing">
                      <Sel value={l.easing ?? "ease-out"} title="Easing" onChange={(v) => void write(patchLink(links, i, { easing: v as Link["easing"] }), "Edit link")} options={EASINGS.map((e) => ({ value: e, label: e === "ease-out" ? "Ease out" : e === "ease-in" ? "Ease in" : e === "ease-in-out" ? "Ease in and out" : e === "linear" ? "Linear" : "Spring" }))} />
                    </Field>
                  </>
                )}
              </div>
              {broken.has(i) && <p className="mt-1.5 text-[11px] leading-snug text-[var(--status-needs-text)]">That frame is gone. Pick another destination.</p>}
              {l.to === "back" && <p className="mt-1.5 text-[11px] leading-snug text-faint">Goes to the frame the viewer came from.</p>}
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}
