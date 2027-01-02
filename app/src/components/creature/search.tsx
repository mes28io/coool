import { Bit, Layer, Paw, type Act } from "./parts";
import "./search.css";

/** Where the glass is drawn; search.css carries it to rest, to the floor on the left and up to the eye. */
const X = 2.7;
const Y = 3.5;
const R = 0.8;
export const search: Act = {
  eyesUpTo: 2.5,
  wideEyes: true,
  Front: ({ size }) => (
    <>
      <span className="cm-search-glass absolute inset-0">
        <Layer size={size}>
          <path d={`M${X + 0.7} ${Y + 0.4}L${X + 1.55} ${Y + 0.85}`} stroke="var(--mark-desk)" strokeWidth={0.55} strokeLinecap="round" />
          <circle cx={X} cy={Y} r={R} fill="var(--mark-paw)" fillOpacity={0.6} />
          <circle cx={X} cy={Y} r={R} fill="none" stroke="var(--mark-desk)" strokeWidth={0.4} />
          {size >= 24 && <path d={`M${X - 0.48} ${Y - 0.05}A0.48 0.48 0 0 1 ${X - 0.05} ${Y - 0.48}`} fill="none" stroke="#fff" strokeOpacity={0.85} strokeWidth={0.15} strokeLinecap="round" />}
          {/* A smaller paw than usual, so the handle shows between it and the ring. */}
          <g transform={`translate(${X + 1.2} ${Y + 0.4}) scale(0.82)`}>
            <Paw x={0} y={0} />
          </g>
        </Layer>
        {/* Seen through the glass, held up: one very big eye. */}
        <Layer size={size} className="cm-search-big cm-fx">
          <circle cx={X} cy={Y} r={0.66} fill="var(--mark-paw)" />
          <ellipse cx={X} cy={Y} rx={0.5} ry={0.6} fill="var(--mark-line)" />
          <circle cx={X + 0.17} cy={Y - 0.24} r={0.19} fill="#fff" fillOpacity={0.95} />
          {size >= 24 && <circle cx={X - 0.18} cy={Y + 0.26} r={0.08} fill="#fff" fillOpacity={0.8} />}
        </Layer>
      </span>
      <Bit className="cm-search-find" />
    </>
  ),
};
