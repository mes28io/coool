// Placing DOM over the canvas: an element follows the camera by writing its own style from a subscription to the
// camera store, so panning and zooming never re-render React. `Pinned` sits at a page point at a fixed screen size
// (markers, cursors); `PageBox` covers a page box and scales with the zoom (outlines).

import { useEffect, useLayoutEffect, useRef, type CSSProperties, type ReactNode } from "react";
import type { Box } from "../../lib/design/geometry";
import type { Camera } from "../../lib/design/panelRules";
import { useCams } from "../../lib/design/store";

export const DEF_CAM: Camera = { x: -200, y: -150, zoom: 1 };
export const camOf = (camKey: string): Camera => useCams.getState().cams[camKey] ?? DEF_CAM;

/** Runs `place(cam, el)` after every render of the caller and on every change of this camera. */
export function useCamPlace<T extends Element>(camKey: string, place: (cam: Camera, el: T) => void) {
  const ref = useRef<T>(null);
  const fn = useRef(place);
  fn.current = place;
  const run = () => {
    if (ref.current) fn.current(camOf(camKey), ref.current);
  };
  useLayoutEffect(run);
  useEffect(() => useCams.subscribe((s, p) => void (s.cams[camKey] !== p.cams[camKey] && run())), [camKey]); // eslint-disable-line react-hooks/exhaustive-deps
  return ref;
}

/** At the page point (x, y): `transform` only, so it never reflows. `onPlace` gets the screen point (for flipping cards). */
export function Pinned({ camKey, x, y, dx = 0, dy = 0, className, style, children, onPlace, ...rest }: { camKey: string; x: number; y: number; dx?: number; dy?: number; className?: string; style?: CSSProperties; children?: ReactNode; onPlace?: (sx: number, sy: number, el: HTMLElement) => void } & Record<`data-${string}`, string | boolean | undefined>) {
  const ref = useCamPlace<HTMLDivElement>(camKey, (cam, el) => {
    const sx = (x - cam.x) * cam.zoom;
    const sy = (y - cam.y) * cam.zoom;
    el.style.transform = `translate3d(${Math.round(sx * 2) / 2 + dx}px, ${Math.round(sy * 2) / 2 + dy}px, 0)`;
    onPlace?.(sx, sy, el);
  });
  return (
    <div ref={ref} className={className} style={{ position: "absolute", left: 0, top: 0, willChange: "transform", ...style }} {...rest}>
      {children}
    </div>
  );
}

/** Covers `box` (page coordinates), growing with the zoom. */
export function PageBox({ camKey, box, className, style, children, ...rest }: { camKey: string; box: Box; className?: string; style?: CSSProperties; children?: ReactNode } & Record<`data-${string}`, string | boolean | undefined>) {
  const ref = useCamPlace<HTMLDivElement>(camKey, (cam, el) => {
    el.style.transform = `translate3d(${(box.x - cam.x) * cam.zoom}px, ${(box.y - cam.y) * cam.zoom}px, 0)`;
    el.style.width = `${box.w * cam.zoom}px`;
    el.style.height = `${box.h * cam.zoom}px`;
  });
  return (
    <div ref={ref} className={className} style={{ position: "absolute", left: 0, top: 0, willChange: "transform", ...style }} {...rest}>
      {children}
    </div>
  );
}
