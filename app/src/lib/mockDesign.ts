// The Design panel in the browser mock (`pnpm dev`, `?design=demo`): an in-memory document per file. The real
// document logic (ops, layout, instances, undo) is Rust's (crates/core/src/design); this stand-in applies the
// simple ops the panel sends so the UI can be worked on in a browser.
import type { Backend } from "./backend";

type DesignApi = Pick<
  Backend,
  | "designList" | "designOpen" | "designApply" | "designUndo" | "designRedo" | "designMeasure" | "designCheck" | "designSync" | "designUnsync" | "designAsset"
  | "designImportImage" | "designExport" | "designRenderDone" | "designReveal" | "onDesignChanged" | "onDesignNote" | "onDesignRender" | "onDesignOpenAsk" | "designFonts" | "onDesignPresence"
>;

export function mockDesign(): DesignApi {
  const no = async () => {
    throw new Error("The Design panel needs the coool app");
  };
  const off = () => () => {};
  return {
    designList: async () => [],
    designOpen: no,
    designApply: no,
    designUndo: async () => null,
    designRedo: async () => null,
    designMeasure: async () => {},
    designCheck: async () => true,
    designSync: async () => {},
    designUnsync: async () => {},
    designAsset: no,
    designImportImage: no,
    designExport: no,
    designRenderDone: async () => {},
    designReveal: async () => {},
    onDesignChanged: off,
    onDesignNote: off,
    onDesignRender: off,
    onDesignOpenAsk: off,
    designFonts: async () => [],
    onDesignPresence: off,
  };
}
