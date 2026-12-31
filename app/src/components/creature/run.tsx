import { Bit, Layer, Paw, type Act } from "./parts";
import "./run.css";

export const run: Act = {
  eyesUpTo: 2.8,
  noLegs: true,
  // A round belly, where its legs would begin.
  Behind: ({ size, legs }) =>
    legs && (
      <Layer size={size}>
        <rect x={0.75} y={3.2} width={3.5} height={1.25} rx={0.42} fill="var(--mark)" />
      </Layer>
    ),
  Front: ({ size }) => (
    <>
      <Layer size={size}>
        <rect x={-0.2} y={4.4} width={5.4} height={0.85} rx={0.42} fill="var(--mark-desk)" />
      </Layer>
      <Layer size={size} className="cm-run-belt">
        {[1.2, 2.26, 3.32, 4.38].map((x) => (
          <rect key={x} x={x} y={4.68} width={0.56} height={0.3} rx={0.14} fill="var(--mark-paw)" />
        ))}
      </Layer>
      {/* The rollers at both ends, over the dashes. */}
      <Layer size={size}>
        {[0.22, 4.78].map((x) => (
          <g key={x}>
            <circle cx={x} cy={4.82} r={0.42} fill="var(--mark-desk)" />
            {size >= 24 && <circle cx={x} cy={4.82} r={0.14} fill="var(--mark-paw)" />}
          </g>
        ))}
      </Layer>
      <Layer size={size} className="cm-run-foot">
        <Paw x={1.05} y={3.45} />
      </Layer>
      <Layer size={size} className="cm-run-foot cm-run-foot-2">
        <Paw x={2.85} y={3.45} />
      </Layer>
      <Bit className="cm-run-dust" />
      <Bit className="cm-run-sweat" />
    </>
  ),
};
