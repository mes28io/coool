// Present's generic hardware, drawn in SVG (original artwork, no product images): a phone, tablet, watch, laptop,
// monitor and a macOS-style window. DeviceBody sits under the frame's canvas; DeviceScreen (status bar, camera pill,
// home indicator) sits over the screen's top and bottom. Geometry comes from lib/design/device.ts.

import { useId } from "react";
import { roundedD, type DeviceKind, type Finish, type Placed } from "../../lib/design/device";

const BLACK = "#050506";
const FONT = '-apple-system, "SF Pro Text", "Geist", system-ui, sans-serif';

const METAL: Record<Finish, { a: string; b: string; rim: string; edge: string; dim: string }> = {
  dark: { a: "#53565e", b: "#2a2b30", rim: "#8a8d97", edge: "#0b0b0d", dim: "#35363b" },
  light: { a: "#f4f5f8", b: "#c7cad2", rim: "#ffffff", edge: "#a2a6b0", dim: "#b4b8c1" },
};

const SHADOW = "drop-shadow(0 34px 38px rgb(0 0 0 / 0.26)) drop-shadow(0 10px 14px rgb(0 0 0 / 0.2)) drop-shadow(0 1px 1.5px rgb(0 0 0 / 0.3))";

export function DeviceBody({ placed, finish, name }: { placed: Placed; finish: Finish; name: string }) {
  const { layout: l, dev } = placed;
  const id = useId().replace(/:/g, "");
  const m = METAL[finish];
  const { W, H, screen: sc } = l;
  const grad = (
    <defs>
      <linearGradient id={`${id}b`} x1="0" y1="0" x2="1" y2="1">
        <stop offset="0" stopColor={m.a} />
        <stop offset="1" stopColor={m.b} />
      </linearGradient>
      <linearGradient id={`${id}h`} x1="0" y1="0" x2="1" y2="0">
        <stop offset="0" stopColor={m.b} />
        <stop offset="0.5" stopColor={m.a} />
        <stop offset="1" stopColor={m.b} />
      </linearGradient>
      <linearGradient id={`${id}v`} x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stopColor={m.a} />
        <stop offset="1" stopColor={m.b} />
      </linearGradient>
      <linearGradient id={`${id}f`} x1="0" y1="0" x2="0" y2="1">
        <stop offset="0" stopColor={m.dim} stopOpacity="0" />
        <stop offset="1" stopColor={m.dim} stopOpacity="0.95" />
      </linearGradient>
    </defs>
  );
  let body: React.ReactNode = null;
  const R = l.radius;
  const rr = (r: number) => [r, r, r, r] as [number, number, number, number];
  switch (l.kind) {
    case "phone":
    case "tablet": {
      const phone = l.kind === "phone";
      const u = Math.min(W, H) / 402;
      const btn = (x: number, y: number, w: number, h: number) => <rect key={`${x}${y}`} x={x} y={y} width={w} height={h} rx={Math.min(w, h) / 2} fill={m.b} stroke={m.edge} strokeWidth={0.5} />;
      body = (
        <>
          {phone && l.landscape ? (
            <>
              {btn(W * 0.15, -3 * u, W * 0.035, 3.5 * u)}
              {btn(W * 0.21, -3 * u, W * 0.065, 3.5 * u)}
              {btn(W * 0.295, -3 * u, W * 0.065, 3.5 * u)}
              {btn(W * 0.25, H - 0.5 * u, W * 0.1, 3.5 * u)}
            </>
          ) : phone ? (
            <>
              {btn(-3 * u, H * 0.15, 3.5 * u, H * 0.035)}
              {btn(-3 * u, H * 0.21, 3.5 * u, H * 0.065)}
              {btn(-3 * u, H * 0.295, 3.5 * u, H * 0.065)}
              {btn(W - 0.5 * u, H * 0.25, 3.5 * u, H * 0.1)}
            </>
          ) : (
            <>
              {btn(W * 0.82, -3, W * 0.07, 3.5)}
              {btn(W - 0.5, H * 0.1, 3.5, H * 0.04)}
            </>
          )}
          <path d={roundedD(0, 0, W, H, rr(R))} fill={`url(#${id}b)`} stroke={m.rim} strokeWidth={1} />
          <path d={roundedD(1.6, 1.6, W - 3.2, H - 3.2, rr(R - 1.6))} fill={BLACK} />
        </>
      );
      break;
    }
    case "watch": {
      const bw = W - 7;
      const band = sc.y - l.bezel;
      const bodyH = H - band * 2;
      const bandW = bw * 0.74;
      const bx = (bw - bandW) / 2;
      body = (
        <>
          <rect x={bx} y={0} width={bandW} height={band + R * 0.4} rx={R * 0.3} fill={`url(#${id}v)`} opacity={0.9} />
          <rect x={bx} y={band + bodyH - R * 0.4} width={bandW} height={band + R * 0.4} rx={R * 0.3} fill={`url(#${id}v)`} opacity={0.9} transform={`rotate(180 ${bx + bandW / 2} ${band + bodyH + band / 2 - R * 0.2})`} />
          <rect x={bw - 1} y={band + bodyH * 0.28} width={8} height={bodyH * 0.14} rx={3.5} fill={m.b} stroke={m.edge} strokeWidth={0.5} />
          <rect x={bw - 1} y={band + bodyH * 0.5} width={5} height={bodyH * 0.09} rx={2.5} fill={m.b} stroke={m.edge} strokeWidth={0.5} />
          <path d={roundedD(0, band, bw, bodyH, rr(R))} fill={`url(#${id}b)`} stroke={m.rim} strokeWidth={1} />
          <path d={roundedD(1.6, band + 1.6, bw - 3.2, bodyH - 3.2, rr(R - 1.6))} fill={BLACK} />
        </>
      );
      break;
    }
    case "laptop": {
      const side = l.bezel;
      const lidX = sc.x - side;
      const lidW = sc.w + 2 * side;
      const lidH = sc.y + sc.h + side + 6;
      const baseH = H - lidH;
      const notchW = W * 0.14;
      body = (
        <>
          {/* the base: a thin wedge wider than the lid, with a thumb notch */}
          <path d={roundedD(0, lidH - 1, W, baseH + 1, [2, 2, baseH * 0.9, baseH * 0.9])} fill={`url(#${id}h)`} stroke={m.rim} strokeWidth={0.8} />
          <path d={roundedD((W - notchW) / 2, lidH - 1, notchW, baseH * 0.5, [0, 0, baseH * 0.45, baseH * 0.45])} fill={m.dim} opacity={0.75} />
          <rect x={lidX + 6} y={lidH - 1.5} width={lidW - 12} height={3} fill={m.edge} opacity={0.55} />
          {/* the lid */}
          <path d={roundedD(lidX, 0, lidW, lidH, [R, R, 4, 4])} fill={`url(#${id}b)`} stroke={m.rim} strokeWidth={1} />
          <path d={roundedD(lidX + 1.5, 1.5, lidW - 3, lidH - 3, [R - 1.5, R - 1.5, 3, 3])} fill={BLACK} />
          <circle cx={W / 2} cy={sc.y / 2} r={Math.min(2.4, sc.y * 0.16)} fill="#15161a" stroke="#2a2c32" strokeWidth={0.6} />
        </>
      );
      break;
    }
    case "monitor": {
      const chin = H - (sc.y + sc.h) - 0; // chin + neck + foot below the screen
      const side = l.bezel;
      const bodyH = sc.y + sc.h + Math.min(chin * 0.34, 44);
      const neckTop = bodyH - 2;
      const footH = Math.min(14, chin * 0.12);
      const neckBottom = H - footH;
      const cx = W / 2;
      body = (
        <>
          <path d={`M${cx - W * 0.05} ${neckTop}L${cx + W * 0.05} ${neckTop}L${cx + W * 0.075} ${neckBottom}L${cx - W * 0.075} ${neckBottom}Z`} fill={`url(#${id}h)`} stroke={m.edge} strokeWidth={0.5} />
          <path d={roundedD(cx - W * 0.17, neckBottom - 1, W * 0.34, footH + 1, [footH * 0.3, footH * 0.3, footH * 0.9, footH * 0.9])} fill={`url(#${id}h)`} stroke={m.rim} strokeWidth={0.8} />
          <path d={roundedD(0, 0, W, bodyH, rr(R))} fill={`url(#${id}b)`} stroke={m.rim} strokeWidth={1} />
          <path d={roundedD(1.5, 1.5, W - 3, sc.y + sc.h + side - 1.5, rr(Math.max(2, R - 1.5)))} fill={BLACK} />
        </>
      );
      break;
    }
    case "window": {
      const bar = sc.y;
      const dark = finish === "dark";
      const bg = dark ? "#2a2b30" : "#ececef";
      body = (
        <>
          <path d={roundedD(0, 0, W, H, rr(12))} fill={bg} />
          <rect x={0} y={bar - 0.5} width={W} height={1} fill={dark ? "#000" : "#c9ccd2"} opacity={dark ? 0.5 : 0.9} />
          <circle cx={19} cy={bar / 2} r={6} fill="#ff5f57" stroke="#00000022" strokeWidth={0.5} />
          <circle cx={39} cy={bar / 2} r={6} fill="#febc2e" stroke="#00000022" strokeWidth={0.5} />
          <circle cx={59} cy={bar / 2} r={6} fill="#28c840" stroke="#00000022" strokeWidth={0.5} />
          <text x={W / 2} y={bar / 2 + 4.6} textAnchor="middle" fontSize={13} fontWeight={600} fontFamily={FONT} fill={dark ? "#d8d9de" : "#4a4c53"}>
            {name.length > 60 ? `${name.slice(0, 59)}…` : name}
          </text>
          <path d={roundedD(0.5, 0.5, W - 1, H - 1, rr(11.5))} fill="none" stroke={dark ? "#ffffff22" : "#00000026"} strokeWidth={1} />
        </>
      );
      break;
    }
    default:
      body = <rect x={0} y={0} width={W} height={H} rx={2} fill={BLACK} />;
  }
  return (
    <svg
      aria-hidden
      data-present-device={l.kind}
      data-present-finish={finish}
      className="pointer-events-none absolute overflow-visible"
      style={{ left: dev.x, top: dev.y, width: dev.w, height: dev.h, filter: SHADOW }}
      viewBox={`0 0 ${W} ${H}`}
    >
      {grad}
      {body}
    </svg>
  );
}

const Signal = ({ x, y, u, c }: { x: number; y: number; u: number; c: string }) => (
  <g fill={c}>
    {[4.2, 6.6, 9, 11.6].map((h, i) => (
      <rect key={i} x={x + i * 5.2 * u} y={y + (11.6 - h) * u} width={3.4 * u} height={h * u} rx={1 * u} />
    ))}
  </g>
);
const Wifi = ({ x, y, u, c }: { x: number; y: number; u: number; c: string }) => (
  <g fill="none" stroke={c} strokeWidth={1.9 * u} strokeLinecap="round" transform={`translate(${x} ${y})`}>
    <path d={`M${1 * u} ${4.4 * u}Q${8 * u} ${-1.6 * u} ${15 * u} ${4.4 * u}`} />
    <path d={`M${3.8 * u} ${7.6 * u}Q${8 * u} ${4 * u} ${12.2 * u} ${7.6 * u}`} />
    <circle cx={8 * u} cy={10.4 * u} r={1.1 * u} fill={c} stroke="none" />
  </g>
);
const Battery = ({ x, y, u, c }: { x: number; y: number; u: number; c: string }) => (
  <g>
    <rect x={x} y={y} width={25 * u} height={12 * u} rx={3.6 * u} fill="none" stroke={c} strokeOpacity={0.45} strokeWidth={1 * u} />
    <rect x={x + 2 * u} y={y + 2 * u} width={17 * u} height={8 * u} rx={2 * u} fill={c} />
    <rect x={x + 26.4 * u} y={y + 4 * u} width={1.7 * u} height={4 * u} rx={0.8 * u} fill={c} fillOpacity={0.5} />
  </g>
);

/** The status bar, camera pill and home indicator over the screen. `ink` is chosen from the frame's top edge. */
export function DeviceScreen({ placed, ink, preset, time }: { placed: Placed; ink: "light" | "dark"; preset?: string; time: string }) {
  const { layout: l, screen: s } = placed;
  const kind: DeviceKind = l.kind;
  const id = useId().replace(/:/g, "");
  if (kind !== "phone" && kind !== "tablet" && kind !== "laptop" && kind !== "monitor" && kind !== "watch") return null;
  const sc = l.screen;
  const w = sc.w;
  const h = sc.h;
  const c = ink === "light" ? "#ffffff" : "#0b0b0d";
  let inner: React.ReactNode = null;
  if (kind === "phone") {
    const u = Math.min(w, h) / 402;
    const android = preset === "android";
    if (l.landscape) {
      inner = (
        <>
          {!android && <rect x={11 * u} y={(h - 124 * u) / 2} width={36 * u} height={124 * u} rx={18 * u} fill="#000" />}
          {android && <circle cx={21 * u} cy={h / 2} r={8.5 * u} fill="#000" />}
          <rect x={w * 0.33} y={h - 13 * u} width={w * 0.34} height={5 * u} rx={2.5 * u} fill={c} opacity={0.92} />
        </>
      );
    } else {
    const cy = (android ? 21 : 29) * u;
    const iconY = cy - 5.8 * u;
    const right = w - (android ? 22 : 30) * u;
    inner = (
      <>
        {!android && <rect x={(w - 124 * u) / 2} y={11 * u} width={124 * u} height={36 * u} rx={18 * u} fill="#000" />}
        {android && <circle cx={w / 2} cy={cy} r={8.5 * u} fill="#000" />}
        <text x={android ? 24 * u : w * 0.22} y={cy + 6 * u} textAnchor={android ? "start" : "middle"} fontSize={17 * u} fontWeight={600} fontFamily={FONT} fill={c}>
          {time}
        </text>
        <Battery x={right - 27.6 * u} y={iconY} u={u} c={c} />
        <Wifi x={right - 27.6 * u - 22 * u} y={iconY + 0.6 * u} u={u} c={c} />
        <Signal x={right - 27.6 * u - 22 * u - 26 * u} y={iconY} u={u} c={c} />
        <rect x={w * 0.33} y={h - 13 * u} width={w * 0.34} height={5 * u} rx={2.5 * u} fill={c} opacity={0.92} />
      </>
    );
    }
  } else if (kind === "tablet") {
    const cy = 16;
    const right = w - 26;
    inner = (
      <>
        <text x={30} y={cy + 4.6} fontSize={13} fontWeight={600} fontFamily={FONT} fill={c}>
          {time}
        </text>
        <Battery x={right - 27.6 * 0.82} y={cy - 5} u={0.82} c={c} />
        <Wifi x={right - 27.6 * 0.82 - 17} y={cy - 4.6} u={0.82} c={c} />
        <rect x={w / 2 - 70} y={h - 12} width={140} height={5} rx={2.5} fill={c} opacity={0.92} />
      </>
    );
  } else if (kind === "watch") {
    const u = w / 208;
    inner = (
      <text x={w - 16 * u} y={26 * u} textAnchor="end" fontSize={16 * u} fontWeight={600} fontFamily={FONT} fill={c}>
        {time}
      </text>
    );
  }
  return (
    <svg aria-hidden className="pointer-events-none absolute" style={{ left: s.x, top: s.y, width: s.w, height: s.h }} viewBox={`0 0 ${w} ${h}`} data-present-statusbar={kind}>
      <defs>
        <clipPath id={id}>
          <path d={roundedD(0, 0, w, h, sc.r)} />
        </clipPath>
      </defs>
      <g clipPath={`url(#${id})`}>{inner}</g>
    </svg>
  );
}
