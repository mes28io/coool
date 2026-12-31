import { Bit, Layer, Paw, type Act } from "./parts";
import "./plan.css";

/** The middle of each row of the list, and how long its line is. */
const ROWS = [
  [3.66, 2.3],
  [4.22, 1.65],
  [4.78, 2.05],
];

export const plan: Act = {
  eyesUpTo: 2.35,
  // A list on a clipboard, standing on the floor.
  Front: ({ size }) => (
    <>
      <Layer size={size}>
        <rect x={0.55} y={3.28} width={4.05} height={1.84} rx={0.34} fill="var(--mark-paw)" stroke="var(--mark-desk)" strokeWidth={0.2} />
        <rect x={1.95} y={3.1} width={1.25} height={0.34} rx={0.14} fill="var(--mark-desk)" />
        {ROWS.map(([y, w]) => (
          <g key={y} fill="var(--mark-desk)">
            <rect x={1.04} y={y - 0.22} width={0.44} height={0.44} rx={0.12} fillOpacity={0.3} />
            <rect x={1.9} y={y - 0.12} width={w} height={0.24} rx={0.12} fillOpacity={0.8} />
          </g>
        ))}
      </Layer>
      {ROWS.map(([y], i) => (
        <Layer key={y} size={size} className={`cm-plan-tick cm-plan-tick-${i + 1}`}>
          <rect x={0.92} y={y - 0.3} width={0.68} height={0.56} rx={0.17} fill="var(--mark-desk)" />
          {size >= 24 && <path d={`M${1.09} ${y}l0.13 0.13l0.23 -0.25`} fill="none" stroke="var(--mark-paw)" strokeWidth={0.13} strokeLinecap="round" strokeLinejoin="round" />}
        </Layer>
      ))}
      <Layer size={size} className="cm-plan-paw">
        <Paw x={-0.2} y={3.75} />
      </Layer>
      <Bit className="cm-plan-done" />
    </>
  ),
};
