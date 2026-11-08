import { afterEach, beforeEach, expect, it } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Results } from "./Results";
import { useApp } from "../store/app";
import { t } from "../i18n";
import type { ModProfile, ScanResult } from "../lib/types";

function profile(id: string, requirement: "both-sides" | "display-only"): ModProfile {
  return {
    id, file_name: `${id}.jar`, file_path: `D:/实例/mods/${id}.jar`, file_size: 1024,
    loader: "fabric", metadata_origin: "fabric.mod.json", descriptor_read: true,
    warnings: [], nested_jars: 0, mod_id: id, display_name: id, description: "",
    version: "1.0", declared_environment: null, entrypoints: [], dependency_sides: [],
    readable: true, read_error: null, overridden: false,
    verdict: { requirement, supporting: [], dissenting: [], inconclusive: [] },
  };
}

beforeEach(() => {
  const profiles = [profile("苹果模组", "both-sides"), profile("香蕉模组", "display-only")];
  const result: ScanResult = {
    run_id: 9, profiles, directory: "D:/实例/mods", cancelled: false,
    finished_at: "2026-11-07T00:00:00Z",
    summary: { total: 2, both_sides: 1, display_only: 1, unresolved: 0, contested: 0, damaged: 0, elapsed_ms: 100 },
  };
  act(() => useApp.setState({ result, live: profiles, scanning: false, filter: "all", search: "", inspectingId: null, restored: false, config: null }));
});

afterEach(cleanup);

it("嵌入视图不重复展示概览，保留表格分类计数与导出", () => {
  const { container } = render(<Results embedded />);
  expect(container.querySelector(".finish-banner")).toBeNull();
  expect(container.querySelector(".stats-grid")).toBeNull();
  expect(screen.getByRole("tab", { name: /两端都需要/ })).toBeTruthy();
  expect(container.querySelector(".results-status-row")).toBeTruthy();
  expect(screen.getByRole("button", { name: t("results.export") })).toBeTruthy();
});

it("嵌入结果视图保留真实表格的筛选、搜索和详情交互", () => {
  render(<Results embedded />);
  expect(screen.getByText("苹果模组")).toBeTruthy();
  expect(screen.getByText("香蕉模组")).toBeTruthy();
  fireEvent.click(screen.getByRole("tab", { name: /仅客户端/ }));
  expect(screen.queryByText("苹果模组")).toBeNull();
  expect(screen.getByText("香蕉模组")).toBeTruthy();
  fireEvent.change(screen.getByRole("textbox", { name: t("table.searchPlaceholder") }), { target: { value: "不存在" } });
  expect(screen.queryByText("香蕉模组")).toBeNull();
  fireEvent.change(screen.getByRole("textbox", { name: t("table.searchPlaceholder") }), { target: { value: "" } });
  fireEvent.click(screen.getByRole("button", { name: /展开详情/ }));
  expect(useApp.getState().inspectingId).toBe("香蕉模组");
  expect(screen.getByRole("button", { name: /收起详情/ })).toBeTruthy();
});
