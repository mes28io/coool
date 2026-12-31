import { Bit, Layer, Paw, type Act } from "./parts";
import "./write.css";

export const write: Act = {
  eyesUpTo: 2.65,
  // Behind the keyboard its legs would leave holes to see through.
  Behind: ({ size, legs }) =>
    legs && (
      <Layer size={size}>
        <rect x={0.95} y={3.6} width={3.1} height={1.1} fill="var(--mark)" />
      </Layer>
    ),
  Front: ({ size }) => (
    <>
      <Layer size={size}>
        <rect x={-0.1} y={4.3} width={5.2} height={0.95} rx={0.34} fill="var(--mark-desk)" />
        {size >= 24 && [0.45, 1.3, 2.15, 3, 3.85].map((x) => <rect key={x} x={x} y={4.62} width={0.5} height={0.32} rx={0.12} fill="var(--mark-paw)" fillOpacity={0.45} />)}
      </Layer>
      <Layer size={size} className="cm-paw">
        <Paw x={0.55} y={3.75} />
      </Layer>
      <Layer size={size} className="cm-paw cm-paw-2">
        <Paw x={3.35} y={3.75} />
      </Layer>
      <Bit className="cm-ink" />
      <Bit className="cm-ink cm-ink-2" />
    </>
  ),
};
