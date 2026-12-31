import { Bit, Layer, type Act } from "./parts";
import "./think.css";

export const think: Act = {
  eyesUpTo: 2.85,
  Held: ({ size }) => (
    <Layer size={size} className="cm-think-paw">
      {/* The thinking hand: under its chin, the first finger up along the cheek. */}
      <path d="M2.55 4.02H3.98V3.86a0.3 0.3 0 0 1 0.6 0V4.55a0.45 0.45 0 0 1 -0.45 0.45H2.55a0.49 0.49 0 0 1 0 -0.98Z" fill="var(--mark-paw)" stroke="var(--mark-eye)" strokeOpacity={0.35} strokeWidth={0.12} />
    </Layer>
  ),
  Front: () => (
    <>
      <Bit className="cm-think-dot" />
      <Bit className="cm-think-dot cm-think-dot-2" />
      <Bit className="cm-think-cloud" />
      <Bit className="cm-think-idea" />
    </>
  ),
};
