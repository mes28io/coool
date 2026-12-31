import { Layer, Paw, type Act } from "./parts";
import "./compact.css";

export const compact: Act = {
  eyesUpTo: 2.55,
  Front: ({ size }) => {
    const cell = (x: number, y: number) => <rect x={x} y={y} width={0.98} height={0.95} rx={0.32} fill="var(--mark-desk)" />;
    return (
      <>
        {/* Loose cells, one pair from each side; drawn where they end up, piled. */}
        <Layer size={size} className="cm-compact-loose cm-fx">
          {cell(1.45, 4.05)}
          {cell(2.57, 4.05)}
        </Layer>
        <Layer size={size} className="cm-compact-loose cm-compact-loose-2 cm-fx">
          {cell(1.45, 3.08)}
          {cell(2.57, 3.08)}
        </Layer>
        {/* What comes out: one neat block with a band round it. */}
        <Layer size={size} className="cm-compact-block">
          <rect x={1.6} y={3.7} width={1.8} height={1.3} rx={0.36} fill="var(--mark-desk)" />
          <rect x={2.28} y={3.7} width={0.44} height={1.3} fill="var(--mark-paw)" />
        </Layer>
        <Layer size={size} className="cm-compact-paw">
          <Paw x={0.2} y={3.75} />
        </Layer>
        <Layer size={size} className="cm-compact-paw cm-compact-paw-2">
          <Paw x={3.7} y={3.75} />
        </Layer>
      </>
    );
  },
};
