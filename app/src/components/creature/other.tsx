import { Bit, Layer, Paw, type Act } from "./parts";
import "./other.css";

export const other: Act = {
  eyesUpTo: 2.4,
  // Its legs would leave holes to see through behind the gear.
  Behind: ({ size, legs }) =>
    legs && (
      <Layer size={size}>
        <rect x={0.95} y={3.6} width={3.1} height={1.1} fill="var(--mark)" />
      </Layer>
    ),
  Front: ({ size }) => (
    <>
      {/* It ends each loop a full turn on, where it began. */}
      <Layer size={size} className="cm-other-gear">
        {[0, 60, 120].map((a) => (
          <rect key={a} x={1.35} y={3.8} width={2.3} height={0.6} rx={0.18} fill="var(--mark-desk)" transform={`rotate(${a} 2.5 4.1)`} />
        ))}
        <circle cx={2.5} cy={4.1} r={0.9} fill="var(--mark-desk)" />
        <circle cx={2.5} cy={4.1} r={0.36} fill="var(--mark-paw)" />
        {size >= 24 && <circle cx={2.5} cy={4.1} r={0.13} fill="var(--mark-desk)" />}
        {/* One mark on it, so the turning shows. */}
        <circle cx={2.5} cy={3.47} r={0.17} fill="var(--mark-paw)" />
      </Layer>
      <Layer size={size}>
        <Paw x={0.3} y={3.95} />
      </Layer>
      <Layer size={size} className="cm-other-paw">
        <Paw x={3.6} y={3.95} />
      </Layer>
      <Bit className="cm-other-chip" />
    </>
  ),
};
