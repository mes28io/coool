import { Bit, type Act } from "./parts";
import "./think.css";

export const think: Act = {
  Front: () => (
    <>
      <Bit className="cm-thought" />
      <Bit className="cm-thought cm-thought-2" />
    </>
  ),
};
