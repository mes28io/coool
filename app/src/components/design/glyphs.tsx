// The inspector's own glyphs, drawn to coool's icon spec (components/icons.tsx): a 16 × 16 viewBox, a 1.5 stroke in
// currentColor, round caps and joins, straight strokes on the .25 / .75 lines (crisp at 2x), about 1px of air.

import type { SVGProps } from "react";

type P = SVGProps<SVGSVGElement> & { size?: number };

const mk = (d: React.ReactNode) =>
  function Glyph({ size = 16, ...p }: P) {
    return (
      <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round" aria-hidden {...p}>
        {d}
      </svg>
    );
  };

/** Rotate 90° clockwise: an open circle with its arrowhead at the top right. */
export const GRotate = mk(<path d="M13.25 8a5.25 5.25 0 11-1.55-3.7M12.25 1.75v2.75H9.5" />);
/** Rotation (the field's label): an angle with its arc. */
export const GAngle = mk(<path d="M2.75 13.25h10.5M2.75 13.25l7.5-9.5M7.25 13.25a4.5 4.5 0 00-1.6-3.45" />);
/** Opacity: a circle, half filled. */
export const GOpacity = mk(
  <>
    <circle cx="8" cy="8" r="5.75" />
    <path d="M8 2.25a5.75 5.75 0 000 11.5z" fill="currentColor" stroke="none" />
  </>,
);
/** Corner radius (the field's label): one rounded corner. */
export const GRadius = mk(<path d="M2.75 13.25V8.75a6 6 0 016-6h4.5" />);
/** Independent corners: four corner marks. */
export const GCorners = mk(<path d="M2.25 5.25v-1.5a1.5 1.5 0 011.5-1.5h1.5M10.75 2.25h1.5a1.5 1.5 0 011.5 1.5v1.5M13.75 10.75v1.5a1.5 1.5 0 01-1.5 1.5h-1.5M5.25 13.75h-1.5a1.5 1.5 0 01-1.5-1.5v-1.5" />);
/** Blend mode: a droplet. */
export const GDrop = mk(<path d="M8 1.75s4.75 4.9 4.75 8.25a4.75 4.75 0 01-9.5 0C3.25 6.65 8 1.75 8 1.75z" />);
/** Ratio locked: two chain links joined. */
export const GLink = mk(<path d="M6.25 9.75l3.5-3.5M5.25 7.25L4 8.5a2.47 2.47 0 003.5 3.5l1.25-1.25M10.75 8.75L12 7.5A2.47 2.47 0 008.5 4l-1.25 1.25" />);
/** Ratio free: the two links apart. */
export const GUnlink = mk(<path d="M5.25 7.25L4 8.5a2.47 2.47 0 003.5 3.5l1.25-1.25M10.75 8.75L12 7.5A2.47 2.47 0 008.5 4l-1.25 1.25" />);

function Axis({ d, vertical, size = 16, ...p }: P & { d: string; vertical?: boolean }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinecap="round" strokeLinejoin="round" aria-hidden {...p}>
      <path d={d} transform={vertical ? "rotate(90 8 8)" : undefined} />
    </svg>
  );
}
/** Fixed size: a span between two stops. */
export const GFixed = (p: P & { vertical?: boolean }) => <Axis d="M2.25 5.25v5.5M13.75 5.25v5.5M2.25 8h11.5" {...p} />;
/** Hug contents: two arrows pointing in. */
export const GHug = (p: P & { vertical?: boolean }) => <Axis d="M1.75 8h4.5M14.25 8h-4.5M4.25 5.75L6.5 8l-2.25 2.25M11.75 5.75L9.5 8l2.25 2.25" {...p} />;
/** Fill the container: two arrows pointing out to the walls. */
export const GFill = (p: P & { vertical?: boolean }) => <Axis d="M1.75 3.75v8.5M14.25 3.75v8.5M4.25 8h7.5M6.25 5.75L4 8l2.25 2.25M9.75 5.75L12 8l-2.25 2.25" {...p} />;
/** Resize to fit: a frame closing in on its content. */
export const GFitFrame = mk(
  <>
    <path d="M2.25 5.25v-1.5a1.5 1.5 0 011.5-1.5h1.5M10.75 2.25h1.5a1.5 1.5 0 011.5 1.5v1.5M13.75 10.75v1.5a1.5 1.5 0 01-1.5 1.5h-1.5M5.25 13.75h-1.5a1.5 1.5 0 01-1.5-1.5v-1.5" />
    <rect x="5.75" y="5.75" width="4.5" height="4.5" rx="1" />
  </>,
);
/** Boolean operations: two overlapping squares. */
export const GBoolean = mk(
  <>
    <rect x="2.25" y="2.25" width="7.5" height="7.5" rx="1.25" />
    <path d="M9.75 6.25h2.5a1.5 1.5 0 011.5 1.5v4.5a1.5 1.5 0 01-1.5 1.5h-4.5a1.5 1.5 0 01-1.5-1.5v-2.5" />
  </>,
);
/** Font size (the field's label): a large T beside a small one. */
export const GFontSize = mk(<path d="M2.25 3.75h6.5M5.5 3.75v9.5M9.75 7.75h4M11.75 7.75v5.5" />);
/** Line height: two rules with a double arrow between them. */
export const GLineHeight = mk(<path d="M2.25 2.75h11.5M2.25 13.25h11.5M8 5.75v4.5M6.5 7.25L8 5.75l1.5 1.5M6.5 8.75L8 10.25l1.5-1.5" />);
/** Letter spacing: two walls with a double arrow between them. */
export const GLetterSpacing = mk(<path d="M2.75 2.75v10.5M13.25 2.75v10.5M5.75 8h4.5M7.25 6.5L5.75 8l1.5 1.5M8.75 6.5L10.25 8l-1.5 1.5" />);
/** Paragraph spacing: two short paragraphs with air between them. */
export const GParagraph = mk(<path d="M2.25 2.75h11.5M2.25 5.75h7M2.25 10.25h11.5M2.25 13.25h7" />);
