import { Bit, Layer, Paw, type Act } from "./parts";
import "./delegate.css";

export const delegate: Act = {
  Front: ({ size }) => (
    <>
      <Bit className="cm-delegate-cell" />
      <Bit className="cm-delegate-cell cm-delegate-cell-2" />
      <Bit className="cm-delegate-cell cm-delegate-cell-3" />
      <Layer size={size} className="cm-delegate-paw">
        <Paw x={-0.2} y={3.45} />
      </Layer>
      <Layer size={size} className="cm-delegate-paw cm-delegate-paw-2">
        <Paw x={4.1} y={3.45} />
      </Layer>
    </>
  ),
};
