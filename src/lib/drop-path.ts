import type { PathProbeResult } from "./bridge";

export function decideDroppedPaths(entries: { path: string; probe: PathProbeResult }[], module: string):
  | { kind: "ignore" }
  | { kind: "pack" }
  | { kind: "multiple" }
  | { kind: "missing" }
  | { kind: "directory"; path: string } {
  if (module !== "build" && module !== "classify") return { kind: "ignore" };
  if (module === "build" && entries.some(({ path, probe }) => probe.entry_type === "file" && /\.(?:zip|mrpack)$/i.test(path))) return { kind: "pack" };
  const directories = entries.filter(({ probe }) => probe.severity !== "error" && probe.entry_type === "directory");
  if (directories.length > 1) return { kind: "multiple" };
  return directories[0] ? { kind: "directory", path: directories[0].path } : { kind: "missing" };
}
