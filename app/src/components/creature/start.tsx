import { Layer, Paw, type Act } from "./parts";
import "./start.css";

export const start: Act = {
  Held: ({ size, eyes }) => (
    <>
      {/* The sleepy face: lids over the eyes and a yawn. It squashes with the body (the same keyframes). */}
      <span className="cm-start-face cm-fx absolute inset-0">
        <Layer size={size} className="cm-start-lids">
          {eyes.map(([x, y]) => (
            <g key={x}>
              <rect x={x - 0.47} y={y - 0.65} width={0.94} height={1.2} rx={0.3} fill="var(--mark)" />
              <path d={`M${x - 0.34} ${y + 0.5}q0.34 0.2 0.68 0`} fill="none" stroke="var(--mark-eye)" strokeWidth={0.24} strokeLinecap="round" />
            </g>
          ))}
        </Layer>
        <Layer size={size} className="cm-start-yawn">
          <ellipse cx={2.5} cy={eyes[0][1] + 0.98} rx={0.46} ry={0.6} fill="var(--mark-eye)" />
        </Layer>
      </span>
      <Layer size={size} className="cm-start-paw">
        <Paw x={-0.2} y={3.45} />
      </Layer>
      <Layer size={size} className="cm-start-paw cm-start-paw-2">
        <Paw x={4.1} y={3.45} />
      </Layer>
    </>
  ),
};
