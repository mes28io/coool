// The layer row under the pointer in the layers list: the canvas outlines that layer, as a hover on the canvas would.

import { create } from "zustand";

export const useRowHover = create<{ id: string | null }>(() => ({ id: null }));
export const setRowHover = (id: string | null) => useRowHover.getState().id !== id && useRowHover.setState({ id });
