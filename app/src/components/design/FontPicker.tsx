// The font family picker: a searchable list of the system's real families (cached for the session), each shown in
// its own face, "System" first. `useFonts` and `familyOf` also feed the weight menu (a family's real styles).

import { useEffect, useRef, useState } from "react";
import { api } from "../../lib/backend";
import { filterFamilies, sortFamilies, SYSTEM_FONT } from "../../lib/design/inspectorRules";
import type { FontFamily } from "../../lib/design/types";
import { ICheck, ISearch } from "../icons";
import { cx } from "../primitives";
import { MIXED, PopButton } from "./ui";

let cache: Promise<FontFamily[]> | null = null;
let loaded: FontFamily[] | null = null;

/** The system's font families, fetched once per session (system-ui first). A failed fetch isn't cached. */
export function loadFonts(): Promise<FontFamily[]> {
  if (!cache) {
    cache = api()
      .designFonts()
      .then((f) => (loaded = sortFamilies(f)))
      .catch(() => {
        cache = null;
        return (loaded = sortFamilies([]));
      });
  }
  return cache;
}

export function useFonts(): FontFamily[] | null {
  const [fonts, setFonts] = useState<FontFamily[] | null>(loaded);
  useEffect(() => {
    let live = true;
    if (!loaded) void loadFonts().then((f) => live && setFonts(f));
    return () => void (live = false);
  }, []);
  return fonts;
}

export const familyOf = (fonts: FontFamily[] | null, name: string | undefined) => fonts?.find((f) => f.family === name);
const label = (family: string) => (family === SYSTEM_FONT ? "System" : family);
const faceOf = (family: string) => (family === SYSTEM_FONT ? `system-ui, -apple-system, "Helvetica Neue", sans-serif` : `"${family.replace(/"/g, "")}", system-ui, sans-serif`);

/** `family` undefined = mixed. */
export function FontPicker({ family, onChange, className }: { family: string | undefined; onChange: (family: string) => void; className?: string }) {
  return (
    <PopButton
      width={236}
      side="left"
      className={className}
      title="Font family"
      data="font-family"
      trigger={
        <>
          <span className={cx("min-w-0 flex-1 truncate", family === undefined && "text-faint")} style={family ? { fontFamily: faceOf(family) } : undefined}>
            {family === undefined ? MIXED : label(family)}
          </span>
          <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" className="shrink-0 text-faint" aria-hidden>
            <path d="M3.75 6l4.25 4.25L12.25 6" />
          </svg>
        </>
      }
    >
      {(close) => <FontList current={family} onPick={(f) => (close(), onChange(f))} />}
    </PopButton>
  );
}

function FontList({ current, onPick }: { current: string | undefined; onPick: (f: string) => void }) {
  const fonts = useFonts();
  const [q, setQ] = useState("");
  const [hi, setHi] = useState(0);
  const list = filterFamilies(fonts ?? [], q);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => setHi(0), [q]);
  useEffect(() => {
    const el = box.current?.querySelector<HTMLElement>(`[data-i="${hi}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }, [hi]);
  useEffect(() => {
    const i = list.findIndex((f) => f.family === current);
    if (i > 0) {
      setHi(i);
      requestAnimationFrame(() => box.current?.querySelector<HTMLElement>(`[data-i="${i}"]`)?.scrollIntoView({ block: "center" }));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- on open
  }, [fonts]);
  return (
    <div className="flex max-h-[360px] flex-col" data-design-font-list>
      <div className="flex h-10 shrink-0 items-center gap-2 border-b border-hairline px-3">
        <ISearch size={13} className="shrink-0 text-faint" />
        <input
          autoFocus
          value={q}
          onChange={(e) => setQ(e.target.value)}
          placeholder="Search fonts"
          spellCheck={false}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "ArrowDown") {
              e.preventDefault();
              setHi((h) => Math.min(list.length - 1, h + 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setHi((h) => Math.max(0, h - 1));
            }
            else if (e.key === "Enter" && list[hi]) onPick(list[hi].family);
          }}
          className="h-7 min-w-0 flex-1 bg-transparent text-[12px] text-fg outline-none placeholder:text-faint"
        />
      </div>
      <div ref={box} className="min-h-0 flex-1 overflow-auto p-1" role="listbox">
        {fonts === null && <div className="px-3 py-4 text-[11.5px] text-faint">Loading fonts…</div>}
        {fonts !== null && list.length === 0 && <div className="px-3 py-4 text-[11.5px] text-faint">No font matches "{q}". Clear the search to see them all.</div>}
        {list.map((f, i) => (
          <button
            key={f.family}
            type="button"
            role="option"
            aria-selected={f.family === current}
            data-i={i}
            onMouseEnter={() => setHi(i)}
            onClick={() => onPick(f.family)}
            className={cx("relative flex h-8 w-full items-center rounded-[7px] pl-6 pr-2 text-left text-[13px]", i === hi && "bg-hover")}
            style={{ fontFamily: faceOf(f.family), contentVisibility: "auto", containIntrinsicSize: "auto 32px" }}
          >
            {f.family === current && <ICheck size={12} className="absolute left-2 text-fg" />}
            <span className="min-w-0 flex-1 truncate">{label(f.family)}</span>
            {f.family === SYSTEM_FONT && <span className="font-sans text-[10.5px] text-faint">Default</span>}
          </button>
        ))}
      </div>
    </div>
  );
}
