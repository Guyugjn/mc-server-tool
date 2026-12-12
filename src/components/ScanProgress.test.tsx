import { readFileSync } from "node:fs";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { t } from "../i18n";
import { skinsForScheme } from "../lib/skins";
import { idleTask } from "../lib/types";
import { useApp } from "../store/app";
import { ScanProgress } from "./ScanProgress";
import { ProgressBar } from "./ui";

beforeEach(() => {
  useApp.setState({ scanTask: idleTask(), stage: null, scanRead: 0, scanPending: null, scanEta: null });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function luminance(hex: string) {
  const [r, g, b] = (hex.match(/[\da-f]{2}/gi) ?? []).map((value) => {
    const srgb = Number.parseInt(value, 16) / 255;
    return srgb <= 0.04045 ? srgb / 12.92 : ((srgb + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function scanBar() {
  return screen.getByRole("progressbar", { name: t("task.scanTitle") });
}

function fill(bar: HTMLElement) {
  return bar.firstElementChild as HTMLElement;
}

describe("扫描进度显示", () => {
  it("60% 有可区分的填充，三项显示值一致，不修改真实读档和待确认计数", () => {
    useApp.setState({
      stage: { kind: "online-progress", done: 20, total: 30 },
      scanTask: { ...idleTask(), status: "running", percent: 60 },
      scanRead: 202,
      scanPending: 7,
    });
    render(<ScanProgress />);
    const bar = scanBar();
    expect(bar.getAttribute("aria-valuenow")).toBe("60");
    expect(bar.getAttribute("aria-valuetext")).toBe("60%");
    expect(fill(bar).style.translate).toBe("-40% 0");
    expect(fill(bar).classList.contains("bg-progress-fill")).toBe(true);
    expect(fill(bar).classList.contains("ui-progress-value")).toBe(true);
    expect(fill(bar).classList.contains("ui-progress-indeterminate")).toBe(false);
    expect(screen.getByText("60%")).toBeTruthy();
    expect(screen.getByText("已读 202 个")).toBeTruthy();
    expect(screen.getByText("待确认 7")).toBeTruthy();
  });

  it("未知进度无无障碍数值，无限和 NaN 不显示伪百分比", () => {
    useApp.setState({ scanTask: { ...idleTask(), status: "running" } });
    render(<ScanProgress />);
    const bar = scanBar();
    expect(bar.getAttribute("aria-valuenow")).toBeNull();
    expect(bar.getAttribute("aria-valuetext")).toBeNull();
    expect(fill(bar).style.translate).toBe("");
    expect(fill(bar).classList.contains("ui-progress-indeterminate")).toBe(true);
    expect(fill(bar).classList.contains("ui-progress-value")).toBe(false);
    for (const percent of [NaN, Infinity]) {
      act(() => useApp.setState({ scanTask: { ...idleTask(), status: "running", percent } }));
      expect(bar.getAttribute("aria-valuenow")).toBeNull();
      expect(screen.queryByText(/%/)).toBeNull();
    }
  });

  it("仅成功显示 100%，收尾、停止中与失败不冒充成功", () => {
    useApp.setState({
      stage: { kind: "online-progress", done: 2, total: 2 },
      scanTask: { ...idleTask(), status: "running", percent: 99.9 },
    });
    render(<ScanProgress />);
    const bar = scanBar();
    expect(screen.getByText(t("task.scanAwaitNext"))).toBeTruthy();
    expect(bar.getAttribute("aria-valuenow")).toBe("99");
    expect(fill(bar).style.translate).toBe("-1% 0");
    act(() => useApp.setState({ stage: { kind: "finished", total: 4 } }));
    expect(screen.getByText(t("task.scanFinalizing"))).toBeTruthy();
    act(() => useApp.setState({ stage: { kind: "finalizing", total: 4 } }));
    expect(bar.getAttribute("aria-valuenow")).toBeNull();
    expect(fill(bar).classList.contains("ui-progress-indeterminate")).toBe(true);
    expect(screen.queryByText("99%")).toBeNull();
    act(() => useApp.setState({ scanTask: { ...idleTask(), status: "cancelling", percent: 100 } }));
    expect(bar.getAttribute("aria-valuenow")).toBe("99");
    expect(fill(bar).classList.contains("bg-unsure")).toBe(true);
    expect(fill(bar).classList.contains("ui-progress-indeterminate")).toBe(false);
    expect(bar.getAttribute("aria-describedby")).toBeNull();
    for (const status of ["cancelled", "failed"] as const) {
      act(() => useApp.setState({ scanTask: { ...idleTask(), status, percent: 100 } }));
      expect(screen.queryByRole("progressbar")).toBeNull();
    }
    act(() => useApp.setState({ scanTask: { ...idleTask(), status: "success", percent: 83 } }));
    expect(scanBar().getAttribute("aria-valuenow")).toBe("100");
    expect(fill(scanBar()).style.translate).toBe("0% 0");
    expect(fill(scanBar()).classList.contains("bg-keep")).toBe(true);
    expect(fill(scanBar()).classList.contains("ui-progress-indeterminate")).toBe(false);
  });

  it("复制副本用独立的未知进度，不沿用扫描百分比", () => {
    useApp.setState({ stage: { kind: "copying-output" }, scanTask: { ...idleTask(), status: "running", percent: 99 } });
    render(<ScanProgress />);
    const bar = screen.getByRole("progressbar", { name: t("task.scanCopyPhase") });
    expect(bar.getAttribute("aria-valuenow")).toBeNull();
    expect(screen.getByText(t("task.scanCopyingOutput"))).toBeTruthy();
    expect(screen.queryByText("99%")).toBeNull();
  });

  it.each([
    ["online-progress", t("task.scanAwaitOnline")],
    ["rechecking", t("task.scanAwaitRecheck")],
  ] as const)("%s 无新结算时只切换文案，不用时间冒充进度", (kind, waiting) => {
    vi.useFakeTimers({ toFake: ["performance", "setTimeout", "clearTimeout"] });
    useApp.setState({
      stage: { kind, done: 2, total: 9 },
      scanTask: { ...idleTask(), status: "running", percent: 60 },
      scanEta: { state: "estimated", remainingMs: 25_000, expiresAt: 15_000 },
    });
    render(<ScanProgress />);
    const bar = scanBar();
    const feedback = screen.getByText(/本阶段预计剩余约/);
    expect(bar.getAttribute("aria-describedby")).toBe(feedback.id);
    act(() => vi.advanceTimersByTime(14_999));
    expect(screen.queryByText(waiting)).toBeNull();
    act(() => vi.advanceTimersByTime(1));
    expect(screen.getByText(waiting)).toBe(feedback);
    expect(feedback.getAttribute("data-scan-eta")).toBe("waiting");
    expect(fill(bar).style.translate).toBe("-40% 0");
    act(() => useApp.setState({
      stage: { kind, done: 3, total: 9 },
      scanTask: { ...idleTask(), status: "running", percent: 66 },
      scanEta: { state: "sampling", expiresAt: 30_000 },
    }));
    expect(screen.getByText(t("task.etaCalculating"))).toBe(feedback);
    expect(bar.getAttribute("aria-valuenow")).toBe("66");
  });

  it("0/0 跳过联网不会被报告为有候选在等待", () => {
    useApp.setState({
      stage: { kind: "online-progress", done: 0, total: 0 },
      scanTask: { ...idleTask(), status: "running", percent: 60 },
    });
    render(<ScanProgress />);
    expect(screen.getByText(t("task.etaUnknown"))).toBeTruthy();
    expect(screen.queryByText(t("task.scanAwaitOnline"))).toBeNull();
  });
});

describe("共享进度条皮肤", () => {
  const css = readFileSync("src/styles.css", "utf8");
  it.each([...skinsForScheme("dark"), ...skinsForScheme("light")])("%s 填充与轨道至少 3:1，运行色不受自适应强调色覆盖", (skin) => {
    render(<ProgressBar value={60} active label="分类进度" />);
    const bar = screen.getByRole("progressbar");
    const block = css.match(new RegExp(`html\\[data-skin="${skin}"\\]\\s*\\{([\\s\\S]*?)\\n\\}`))?.[1];
    expect(block, skin).toBeTruthy();
    expect(block).toContain("--color-brand: var(--color-progress-fill);");
    for (const tone of [fill(bar).className.match(/bg-(progress-fill)\b/)?.[1], "keep", "unsure"]) {
      expect(tone).toBeDefined();
      const color = block?.match(new RegExp(`--color-${tone}:\\s*(#[\\da-fA-F]{6});`))?.[1];
      const track = block?.match(/--color-surface-active:\s*(#[\da-fA-F]{6});/)?.[1];
      expect(color).toBeDefined();
      expect(track).toBeDefined();
      const a = luminance(color!);
      const b = luminance(track!);
      expect((Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05), `${skin}: ${tone}`).toBeGreaterThanOrEqual(3);
    }
  });
});
