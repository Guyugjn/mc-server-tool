/** 整体缩放使用 WebView 的排版缩放，不改变原生窗口尺寸。 */
import { IN_TAURI } from "./bridge";

export const DEFAULT_UI_SCALE = 100;

export function applyCompactLayout(compact: boolean = true): void {
  document.documentElement.dataset.compactLayout = String(compact);
}
export const UI_SCALE_OPTIONS = [75, 80, 90, 100, 110, 125] as const;

export function normalizeUiScale(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.min(125, Math.max(75, Math.round(value)))
    : DEFAULT_UI_SCALE;
}

/** 串行应用，避免较早的原生调用晚到后覆盖新的缩放比例。失败不阻塞后续重试。 */
export function createUiScaleApplier(applyFactor: (factor: number) => Promise<void>) {
  let tail = Promise.resolve();
  let applied: number | null = null;
  return (percent: unknown): Promise<void> => {
    const normalized = normalizeUiScale(percent);
    const current = tail.then(async () => {
      if (applied === normalized) return;
      await applyFactor(normalized / 100);
      applied = normalized;
    });
    tail = current.catch(() => {});
    return current;
  };
}

export const applyUiScale = createUiScaleApplier(async (factor) => {
  // 网页预览没有原生 WebView，不采用 CSS transform 伪造缩放或改变固定定位语义。
  if (!IN_TAURI || !("__TAURI_INTERNALS__" in window)) return;
  const { getCurrentWebview } = await import("@tauri-apps/api/webview");
  await getCurrentWebview().setZoom(factor);
});
