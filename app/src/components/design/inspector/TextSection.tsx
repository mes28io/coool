// 9. Text: family (searchable, each in its own face), weight from the family's real styles, size, line height, letter and
// paragraph spacing, align, decoration, case, list, text styles. With a range selected in the inline editor the same
// controls style that range by writing `runs` (applyRunStyle keeps them sorted and non-overlapping).

import { GFontSize, GLetterSpacing, GLineHeight, GParagraph } from "../glyphs";
import { fontOf } from "../../../lib/design/doc";
import { applyRunStyle, cpLen, rangeFont, styleKey, styleOptions, uniqueId, type RunPatch } from "../../../lib/design/inspectorRules";
import { shared } from "../../../lib/design/panelRules";
import type { Font, FontR } from "../../../lib/design/types";
import { ColorField } from "../ColorPicker";
import { useTextSel } from "../Editors";
import { familyOf, FontPicker, useFonts } from "../FontPicker";
import { IconMenu, MenuRow, NumField, Section, SegRow, Select } from "../ui";
import { IMore } from "../../icons";
import type { Ctx } from "./shared";

const Lines = ({ rows }: { rows: [number, number][] }) => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden>
    {rows.map(([x1, x2], i) => (
      <path key={i} d={`M${x1} ${3.5 + i * 3}H${x2}`} />
    ))}
  </svg>
);
const ALIGN = [
  { value: "left", label: <Lines rows={[[2, 13], [2, 9], [2, 12], [2, 8]]} />, title: "Align left" },
  { value: "center", label: <Lines rows={[[2, 14], [4.5, 11.5], [3, 13], [5, 11]]} />, title: "Align centre" },
  { value: "right", label: <Lines rows={[[3, 14], [7, 14], [4, 14], [8, 14]]} />, title: "Align right" },
  { value: "justify", label: <Lines rows={[[2, 14], [2, 14], [2, 14], [2, 14]]} />, title: "Justify" },
] as const;

/** The keys a range can carry on its own (the rest belong to the whole text). */
const RANGE_KEYS = new Set(["family", "size", "weight", "italic", "letterSpacing", "decoration"]);

export function TextSection({ c }: { c: Ctx }) {
  const { doc, nodes, single } = c;
  const fonts = useFonts();
  const sel = useTextSel();
  const range = single && sel.id === c.ids[0] && sel.start !== sel.end ? { start: sel.start, end: sel.end, text: sel.text } : null;
  const fs = nodes.map((n) => fontOf(doc, n));
  const rf = range && single ? rangeFont(range.text, single.runs, range.start, range.end) : null;
  const f = <K extends keyof FontR>(k: K): FontR[K] | undefined => {
    if (rf && RANGE_KEYS.has(k)) {
      if (rf.mixed.includes(k)) return undefined;
      return (rf.font[k as keyof Font] as FontR[K] | undefined) ?? fs[0][k];
    }
    const s = shared(fs.map((x) => x[k]));
    return s.mixed ? undefined : (s.value as FontR[K]);
  };
  /** One edit: whole text (the font object merges) or the selected range (runs). */
  const put = (patch: Record<string, unknown>, what: string) => {
    const keys = Object.keys(patch);
    if (range && single && keys.every((k) => RANGE_KEYS.has(k))) {
      const runs = applyRunStyle(range.text, single.runs, range.start, range.end, { font: patch as RunPatch["font"] });
      // The box may hold text not saved yet: send it with the ranges so the two agree.
      c.set({ ...(range.text !== (single.text ?? "") ? { text: range.text } : {}), runs: runs.length ? runs : null }, what);
      return;
    }
    c.set({ font: patch }, what);
  };
  const family = f("family");
  const fam = familyOf(fonts, family);
  const opts = styleOptions(fam);
  const weight = f("weight"), italic = f("italic");
  const wk = weight === undefined || italic === undefined ? undefined : styleKey(weight, italic);
  const wOptions = [...opts.map((o) => ({ value: styleKey(o.weight, o.italic), label: o.label })), ...(wk && !opts.some((o) => styleKey(o.weight, o.italic) === wk) ? [{ value: wk, label: `${weight}${italic ? " italic" : ""}` }] : [])];
  const textStyles = doc.styles.text ?? [];
  const ts = shared(nodes.map((n) => n.textStyle ?? ""));
  const mode = shared(nodes.map((n) => n.textSize ?? "auto-width"));
  const list = shared(nodes.map((n) => n.list ?? "none"));
  const createStyle = () => {
    const u = uniqueId("text", textStyles.map((s) => s.id));
    const font = fs[0];
    const own: Record<string, null> = Object.fromEntries(["family", "size", "weight", "italic", "lineHeight", "letterSpacing", "align", "decoration", "case", "paragraphSpacing"].map((k) => [k, null]));
    void c.send(
      [
        { op: "style", kind: "text", id: u.id, name: `Text ${u.n}`, font: { family: font.family, size: font.size, weight: font.weight, italic: font.italic || undefined, lineHeight: font.lineHeight, letterSpacing: font.letterSpacing, align: font.align, decoration: font.decoration, case: font.case, paragraphSpacing: font.paragraphSpacing } },
        { op: "update", ids: c.ids, textStyle: u.id, font: own },
      ],
      `Create text style Text ${u.n}`,
    );
  };
  const runFill = rf?.fillsMixed ? undefined : (rf?.fills?.[0] && (typeof rf.fills[0] === "string" ? rf.fills[0] : (rf.fills[0] as { color?: string }).color)) || null;
  return (
    <Section
      title="Text"
      data="text"
      action={
        !range && !ts.mixed && !ts.value ? (
          <IconMenu title="More text options" icon={<IMore size={16} />} data="text-more">
            {(close) => (
              <div className="p-1">
                <MenuRow onClick={() => (close(), createStyle())} data="create-text-style">Create text style</MenuRow>
              </div>
            )}
          </IconMenu>
        ) : undefined
      }
    >
      {range && single && (
        <div className="flex items-center justify-between rounded-[8px] bg-[color-mix(in_oklab,var(--text)_5%,transparent)] px-2.5 py-1.5 text-[11.5px] text-fg" data-design-range title="Size, weight, spacing and decoration style the selected text; alignment, line height and case apply to the whole text">
          <span>
            Selected text · {cpLen(Array.from(range.text).slice(range.start, range.end).join(""))} characters
          </span>
          <button
            type="button"
            className="rounded-[5px] px-1.5 py-0.5 text-[11px] font-medium text-dim hover:bg-hover hover:text-fg"
            onClick={() => {
              const runs = applyRunStyle(range.text, single.runs, range.start, range.end, { font: Object.fromEntries([...RANGE_KEYS].map((k) => [k, null])) as RunPatch["font"], fills: null });
              c.set({ ...(range.text !== (single.text ?? "") ? { text: range.text } : {}), runs: runs.length ? runs : null }, "text formatting");
            }}
            title="Remove the styling of the selected text"
          >
            Clear
          </button>
        </div>
      )}
      {!range && textStyles.length > 0 && (
        <Select value={ts.mixed ? undefined : (ts.value ?? "")} options={[{ value: "", label: "No text style" }, ...textStyles.map((s) => ({ value: s.id, label: s.name }))]} onChange={(v) => c.set({ textStyle: v || null }, "text style")} title="A text style sets the font for every layer that uses it" data="text-style" />
      )}
      <FontPicker family={family} onChange={(v) => put({ family: v }, "font")} />
      <div className="grid grid-cols-2 gap-2">
        <Select
          value={wk}
          options={wOptions}
          onChange={(k) => {
            const it = k.endsWith("i");
            put({ weight: parseInt(k, 10), italic: it ? true : null }, "weight");
          }}
          title="Weight and style"
          data="font-weight"
        />
        <NumField label={<GFontSize size={14} />} title="Font size" value={f("size")} min={1} max={2000} onCommit={(v) => put({ size: v }, "text size")} data="font-size" />
        <NumField label={<GLineHeight size={14} />} title="Line height (px)" value={f("lineHeight")} min={1} onCommit={(v) => c.set({ font: { lineHeight: v } }, "line height")} data="font-lh" />
        <NumField label={<GLetterSpacing size={14} />} title="Letter spacing (px)" value={f("letterSpacing")} step={0.1} onCommit={(v) => put({ letterSpacing: v }, "letter spacing")} data="font-ls" />
        <NumField label={<GParagraph size={14} />} title="Space between paragraphs (px)" value={f("paragraphSpacing")} min={0} onCommit={(v) => c.set({ font: { paragraphSpacing: v } }, "paragraph spacing")} data="font-ps" />
      </div>
      <SegRow value={f("align") as "left" | undefined} options={[...ALIGN]} onChange={(v) => c.set({ font: { align: v } }, "text alignment")} className="w-full" data="font-align" />
      <div className="grid grid-cols-2 gap-2">
        <SegRow
          value={f("decoration") as "none" | undefined}
          className="min-w-0"
          data="font-decoration"
          options={[
            { value: "none", label: <span className="text-faint">–</span>, title: "No decoration" },
            { value: "underline", label: <span className="underline">U</span>, title: "Underline" },
            { value: "strikethrough", label: <span className="line-through">S</span>, title: "Strikethrough" },
          ]}
          onChange={(v) => put({ decoration: v === "none" ? null : v }, "decoration")}
        />
        <SegRow
          value={f("case") as "none" | undefined}
          className="min-w-0"
          data="font-case"
          options={[
            { value: "none", label: <span className="text-faint">–</span>, title: "Case as typed" },
            { value: "upper", label: "AA", title: "UPPERCASE" },
            { value: "lower", label: "aa", title: "lowercase" },
            { value: "title", label: "Aa", title: "Title Case" },
          ]}
          onChange={(v) => c.set({ font: { case: v === "none" ? null : v } }, "text case")}
        />
      </div>
      <SegRow
        value={list.mixed ? undefined : (list.value as "none" | "bullet" | "number")}
        className="w-full"
        data="text-list"
        options={[{ value: "none", label: <span className="text-faint">–</span>, title: "No list" }, { value: "bullet", label: "•", title: "Bulleted list" }, { value: "number", label: "1.", title: "Numbered list" }]}
        onChange={(v) => c.set({ list: v === "none" ? null : v }, "list")}
      />
      <Select
        value={mode.mixed ? undefined : (mode.value as "auto-width" | "auto-height" | "fixed")}
        options={[{ value: "auto-width", label: "Grows with the text" }, { value: "auto-height", label: "Wraps at its width" }, { value: "fixed", label: "Fixed size" }]}
        onChange={(v) => c.set({ textSize: v }, "text sizing")}
        title="How the box follows the text"
        data="text-size"
      />
      {range && single && (
        <div className="flex flex-col gap-1">
          <div className="text-[11px] text-faint">Selected text colour</div>
          <ColorField
            doc={doc}
            value={runFill === undefined ? undefined : runFill}
            allowNone
            data="run-color"
            onCommit={(v) => {
              const runs = applyRunStyle(range.text, single.runs, range.start, range.end, { fills: v ? [v] : null });
              c.set({ ...(range.text !== (single.text ?? "") ? { text: range.text } : {}), runs: runs.length ? runs : null }, "text colour");
            }}
          />
        </div>
      )}
    </Section>
  );
}
