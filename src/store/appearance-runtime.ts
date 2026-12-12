import type { BackgroundConfig } from "../lib/types";

export function createAppearanceRuntime() {
  return {
    bgSeq: 0,
    paletteSeq: 0,
    backgroundSaveFlight: null as Promise<void> | null,
    backgroundEditSeq: 0,
    backgroundFileRevision: 0,
    appearanceEditSeq: { theme: 0, density: 0, skin: 0, scale: 0, layout: 0, wallpaper: 0, palette: 0, reset: 0 },
    scaleApplications: new Set<Promise<void>>(),
    paletteCalculations: new Set<Promise<unknown>>(),
    backgroundSaved: null as BackgroundConfig | null,
    backgroundFileFlight: null as Promise<void> | null,
    backgroundWaiting: new Set<Promise<void>>(),
  };
}
