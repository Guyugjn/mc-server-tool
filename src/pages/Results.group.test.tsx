import { afterEach, beforeEach, expect, it } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Results } from "./Results";
import { useApp } from "../store/app";
import { t } from "../i18n";
import type { ModProfile, ScanResult } from "../lib/types";

const profile: ModProfile = {
  id: "模组", file_name: "模组.jar", file_path: "D:/实例/mods/模组.jar", file_size: 1024,
  loader: "fabric", metadata_origin: "fabric.mod.json", descriptor_read: true,
  warnings: [], nested_jars: 0, mod_id: "mod", display_name: "模组", description: "",
  version: "1.0", declared_environment: null, entrypoints: [], dependency_sides: [],
  readable: true, read_error: null, overridden: false,
  verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [] },
};

beforeEach(() => {
  const result: ScanResult = {
    run_id: 1, profiles: [profile], directory: "D:/实例/mods", cancelled: false,
    finished_at: "2026-11-07T00:00:00Z",
    summary: { total: 1, both_sides: 0, display_only: 0, unresolved: 1, contested: 0, damaged: 0, elapsed_ms: 100 },
  };
  act(() => useApp.setState({ result, live: [profile], scanning: false, filter: "all", search: "", inspectingId: null, restored: false, config: null }));
});

afterEach(cleanup);

it("统计、分类标签和相邻操作共用背景并保持筛选语义", () => {
  render(<Results />);
  const tabs = screen.getByRole("tablist");
  expect(tabs.classList.contains("button-group-surface")).toBe(true);
  const selectedTab = screen.getByRole("tab", { name: /待确认/ });
  fireEvent.click(selectedTab);
  expect(selectedTab.getAttribute("aria-selected")).toBe("true");
  const stats = document.querySelector(".stats-grid");
  expect(stats?.classList.contains("button-group-surface")).toBe(true);
  expect(stats?.querySelectorAll(":scope > button")).toHaveLength(4);
  const copyButton = screen.getByRole("button", { name: t("results.copySummary") });
  expect(copyButton.parentElement?.classList.contains("button-group-surface")).toBe(true);
  expect(copyButton.parentElement?.querySelectorAll(":scope > button")).toHaveLength(2);
  const completion = screen.getByRole("button", { name: t("results.complete.viewUnresolved") });
  expect(completion.parentElement?.classList.contains("button-group-surface")).toBe(true);
  fireEvent.click(completion);
  expect(useApp.getState().filter).toBe("unresolved");
});

it("仅有一个空结果操作时不添加共享背景", () => {
  render(<Results />);
  fireEvent.click(screen.getByRole("tab", { name: /仅客户端/ }));
  const viewAll = screen.getByRole("button", { name: t("common.viewAll") });
  expect(viewAll.parentElement?.classList.contains("button-group-surface")).toBe(false);
});
