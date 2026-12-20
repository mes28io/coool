// The inspector's glyphs, on the same 24 grid and rule as Design mode's set in components/icons.tsx: viewBox 0 0 24 24,
// stroke currentColor 1.75, round caps and joins. Path data from Lucide (https://lucide.dev), ISC License:
//   Copyright (c) for portions of Lucide are held by Cole Bemis 2013-2022 as part of Feather (MIT).
//   All other copyright (c) for Lucide are held by Lucide Contributors 2022.
//   Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby
//   granted, provided that the above copyright notice and this permission notice appear in all copies.
//   THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE.
// Glyphs marked "own" have no good Lucide match and are drawn on the same grid in Lucide's style.

import type { SVGProps } from "react";

type P = SVGProps<SVGSVGElement> & { size?: number };

const svg = (size: number, p: SVGProps<SVGSVGElement>, children: React.ReactNode) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.75} strokeLinecap="round" strokeLinejoin="round" aria-hidden {...p}>
    {children}
  </svg>
);

const mk = (d: React.ReactNode) =>
  function Glyph({ size = 16, ...p }: P) {
    return svg(size, p, d);
  };

/** Rotate 90° clockwise: Lucide rotate-cw. */
export const GRotate = mk(<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8M21 3v5h-5" />);
/** Rotation (the field's label): an angle with its arc (own). */
export const GAngle = mk(<path d="M4 20h16M4 20L15 5M10 20a6.5 6.5 0 0 0-2.2-4.9" />);
/** Opacity: a circle, half filled (own). */
export const GOpacity = mk(
  <>
    <circle cx="12" cy="12" r="9" />
    <path d="M12 3a9 9 0 0 0 0 18z" fill="currentColor" />
  </>,
);
/** Corner radius (the field's label): one rounded corner (own). */
export const GRadius = mk(<path d="M4 20v-7a9 9 0 0 1 9-9h7" />);
/** Independent corners: Lucide scan. */
export const GCorners = mk(<path d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2" />);
/** Blend mode: Lucide droplet. */
export const GDrop = mk(<path d="M12 22a7 7 0 0 0 7-7c0-2-1-3.9-3-5.5s-3.5-4-4-6.5c-.5 2.5-2 4.9-4 6.5C6 11.1 5 13 5 15a7 7 0 0 0 7 7z" />);
/** Ratio locked: Lucide link-2. */
export const GLink = mk(<path d="M9 17H7A5 5 0 0 1 7 7h2M15 7h2a5 5 0 1 1 0 10h-2M8 12h8" />);
/** Ratio free: Lucide link-2-off. */
export const GUnlink = mk(<path d="M9 17H7A5 5 0 0 1 7 7M15 7h2a5 5 0 0 1 4 8M8 12h4M2 2l20 20" />);

function Axis({ children, vertical, size = 16, ...p }: P & { children: React.ReactNode; vertical?: boolean }) {
  return svg(size, p, <g transform={vertical ? "rotate(90 12 12)" : undefined}>{children}</g>);
}
/** Fixed size: a span between two stops (own). */
export const GFixed = (p: P & { vertical?: boolean }) => <Axis {...p}><path d="M3 8v8M21 8v8M3 12h18" /></Axis>;
/** Hug contents: two arrows pointing in (own). */
export const GHug = (p: P & { vertical?: boolean }) => <Axis {...p}><path d="M2 12h7M22 12h-7M6 8l4 4-4 4M18 8l-4 4 4 4" /></Axis>;
/** Fill the container: two arrows pointing out to the walls (own). */
export const GFill = (p: P & { vertical?: boolean }) => <Axis {...p}><path d="M3 5v14M21 5v14M7 12h10M10 8l-4 4 4 4M14 8l4 4-4 4" /></Axis>;
/** Resize to fit: a frame closing in on its content (own). */
export const GFitFrame = mk(
  <>
    <path d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2" />
    <rect x="8" y="8" width="8" height="8" rx="1.5" />
  </>,
);
/** Boolean operations: two overlapping squares (own). */
export const GBoolean = mk(
  <>
    <rect x="3" y="3" width="11" height="11" rx="2" />
    <path d="M14 10h5a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-7a2 2 0 0 1-2-2v-5" />
  </>,
);
/** Font size (the field's label): a large T beside a small one (own). */
export const GFontSize = mk(<path d="M3 7V5h11v2M8.5 5v14M6 19h5M15 12h6M18 12v7" />);
/** Line height: two rules with arrows between (own). */
export const GLineHeight = mk(<path d="M4 4h16M4 20h16M12 8v8M9.5 10.5L12 8l2.5 2.5M9.5 13.5L12 16l2.5-2.5" />);
/** Letter spacing: two rules with arrows between (own). */
export const GLetterSpacing = mk(<path d="M4 4v16M20 4v16M8 12h8M10.5 9.5L8 12l2.5 2.5M13.5 9.5L16 12l-2.5 2.5" />);
/** Paragraph: Lucide align-left style, four lines (own). */
export const GParagraph = mk(<path d="M3 5h18M3 10h11M3 15h18M3 20h11" />);
