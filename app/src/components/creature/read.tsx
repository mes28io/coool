import { Bit, Layer, Paw, type Act } from "./parts";
import "./read.css";

/** The right page, from the spine out. The left one is its mirror, so a turned page lands exactly on it. */
const PAGE = "M2.5 3.72Q3.55 3.08 4.9 3.2L4.9 4.5Q3.55 4.38 2.5 4.92Z";
const MIRROR = "matrix(-1 0 0 1 5 0)";

function Page({ lines }: { lines: boolean }) {
  return (
    <>
      <path d={PAGE} fill="var(--mark-paw)" stroke="var(--mark-desk)" strokeWidth={0.13} strokeLinejoin="round" />
      {lines && <path d="M2.85 3.9Q3.6 3.5 4.5 3.55M2.85 4.3Q3.6 3.9 4.5 3.95" fill="none" stroke="var(--mark-desk)" strokeOpacity={0.55} strokeWidth={0.14} strokeLinecap="round" />}
    </>
  );
}

export const read: Act = {
  eyesUpTo: 2.55,
  Held: ({ size }) => (
    <>
      <Layer size={size}>
        {/* The cover shows around the pages: the dark V that says "book" when it is small. */}
        <path d="M-0.2 3.12Q1.3 2.98 2.5 3.66Q3.7 2.98 5.2 3.12L5.2 4.82Q3.7 4.68 2.5 5.22Q1.3 4.68 -0.2 4.82Z" fill="var(--mark-desk)" stroke="var(--mark-desk)" strokeWidth={0.08} strokeLinejoin="round" />
        <g transform={MIRROR}>
          <Page lines={size >= 24} />
        </g>
        <Page lines={size >= 24} />
      </Layer>
      <Layer size={size} className="cm-read-leaf">
        <Page lines={size >= 24} />
      </Layer>
      <Layer size={size} className="cm-read-hold">
        <Paw x={-0.22} y={3.85} />
      </Layer>
      <Layer size={size} className="cm-read-turn">
        <Paw x={4.12} y={3.85} />
      </Layer>
      <Bit className="cm-read-idea" />
    </>
  ),
};
