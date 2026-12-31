import { Bit, Layer, type Act } from "./parts";
import "./think.css";

export const think: Act = {
  eyesUpTo: 2.85,
  Held: ({ size }) => (
    <Layer size={size} className="cm-think-paw">
      {/* The thinking hand: under its chin, the first finger up along the cheek. */}
      <path d="M2.75 3.65H3.85V3.15a0.32 0.32 0 0 1 0.64 0V4.3a0.45 0.45 0 0 1 -0.45 0.45H2.75a0.55 0.55 0 0 1 0 -1.1Z" fill="var(--mark-paw)" stroke="var(--mark-eye)" strokeOpacity={0.35} strokeWidth={0.12} />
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
