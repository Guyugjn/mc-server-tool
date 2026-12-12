import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import { TopBar } from "./TopBar";
import { useApp } from "../store/app";
import { t } from "../i18n";

beforeEach(() => {
  useApp.setState({ module: "classify", classifyTab: "scan", settingsTab: "sources", clientInstance: null, building: false, buildResult: null });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

it("分类顶栏只保留标题，主要动作由当前步骤承载", () => {
  render(<TopBar />);
  expect(screen.getByRole("heading", { name: t("classify.title") })).toBeTruthy();
  expect(screen.queryByRole("tablist")).toBeNull();
  expect(screen.queryByRole("button", { name: t("classify.startScan") })).toBeNull();
  expect(screen.queryByRole("button")).toBeNull();
});

it("同一标题外壳服务分类、生成和设置", () => {
  const { container } = render(<TopBar />);
  const header = container.querySelector("header");
  act(() => useApp.getState().setModule("settings"));
  expect(useApp.getState().module).toBe("settings");
  expect(screen.getByRole("heading", { name: t("settings.title") })).toBeTruthy();
  expect(screen.getByText(t("settings.tab.sources"))).toBeTruthy();
  act(() => useApp.getState().setSettingsTab("appearance"));
  expect(screen.getByText(t("settings.tab.appearance"))).toBeTruthy();
  act(() => useApp.getState().setModule("build"));
  expect(container.querySelector("header")).toBe(header);
  expect(screen.getByRole("heading", { name: t("sidebar.nav.build") })).toBeTruthy();
});
