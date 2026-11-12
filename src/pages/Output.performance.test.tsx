import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { OutputPreviewTable } from "./Output";
import type { CopyItem } from "../lib/types";

const items = (count: number): CopyItem[] => Array.from({ length: count }, (_, index) => ({
  file_name: `模组-${index}.jar`, to: `D:/输出/长路径/${index}/模组-${index}.jar`, from: `D:/mods/${index}.jar`,
  file_size: index + 1024, requirement: "both-sides",
}));
beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(256);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

it.each([300, 1500, 10000])("%s条预览首帧与挂载后均保持有界DOM而非全量回退", (count) => {
  const { container } = render(<OutputPreviewTable items={items(count)} />);
  expect(container.querySelectorAll("tbody tr[aria-rowindex]").length).toBeLessThanOrEqual(34);
  expect(screen.getByRole("table").getAttribute("aria-rowcount")).toBe(String(count + 1));
  expect(screen.getByRole("region", { name: "预览" }).tabIndex).toBe(0);
  expect(screen.getByText("模组-0.jar").title).toBe("模组-0.jar");
});

it("真正滚动到中间与末尾后内容、顺序与完整目标路径仍可访问", async () => {
  const data = items(1500);
  const { container } = render(<OutputPreviewTable items={data} />);
  const scroller = screen.getByRole("region", { name: "预览" });
  for (const index of [750, 1499, 0]) {
    await act(async () => {
      scroller.scrollTop = index * 28;
      fireEvent.scroll(scroller);
    });
    expect(screen.getByText(data[index]!.file_name).title).toBe(data[index]!.file_name);
    expect(screen.getByText(data[index]!.to).title).toBe(data[index]!.to);
    expect(container.querySelectorAll("tbody tr[aria-rowindex]").length).toBeLessThanOrEqual(34);
    const indices = [...container.querySelectorAll("tbody tr[aria-rowindex]")].map((row) => Number(row.getAttribute("aria-rowindex")));
    expect(indices).toEqual([...indices].sort((a, b) => a - b));
  }
});

it("未测出尺寸时也不回退全量；换预览不保留旧数据", () => {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(0);
  const { container, rerender } = render(<OutputPreviewTable items={items(1500)} />);
  expect(container.querySelectorAll("tbody tr[aria-rowindex]").length).toBeLessThanOrEqual(34);
  rerender(<OutputPreviewTable items={[{ ...items(1)[0]!, file_name: "新一轮.jar" }]} />);
  expect(screen.getByText("新一轮.jar")).toBeTruthy();
  expect(screen.queryByText("模组-0.jar")).toBeNull();
});
