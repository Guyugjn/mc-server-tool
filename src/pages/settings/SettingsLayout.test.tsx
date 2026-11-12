/** 设置入口与内容归属的回归测试。 */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { Sidebar } from "../../components/Sidebar";
import { AppearanceSettings } from "./Appearance";
import { PathsSettings } from "./Paths";
import { About } from "../About";
import { useApp } from "../../store/app";
import { t } from "../../i18n";

vi.mock("../../lib/bridge", () => ({
  IN_TAURI: true,
  saveConfig: vi.fn(async () => {}),
  formatUserError: (e: unknown) => String(e),
  defaultRules: vi.fn(async () => ({ client_entrypoint_hints: [], rows: [{ order: 1, id: "本地规则夹具", description: "", condition: "测试条件", requirement: "unresolved", verdict: "待确认" }] })),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

beforeEach(() => {
  useApp.setState({
    module: "settings", settingsTab: "sources", result: null, selfCheck: null, appInfo: null,
    config: {
      ui: { theme: "light", density: "comfortable", skin: "paper", material: "frosted", glass: true, background: { enabled: false, file: null, fit: "cover", opacity: 0.85, dim: 0.28, blur: 0.12, card_opacity: 0.62, backdrop_blur: 0 } },
      paths: {}, sources: [], scan: { retries: 2 }, recheck: { enabled: false }, overrides: [],
    } as never,
  });
});
afterEach(cleanup);

it("分类主标题与结果标签分别命名", () => {
  expect(t("classify.title")).toBe("分类模组");
  expect(t("classify.tab.results")).toBe("分类结果");
});
it("设置导航移除规则独立入口并提供常规与关于", () => {
  render(<Sidebar />);
  expect(screen.queryByRole("button", { name: "判定规则" })).toBeNull();
  expect(screen.getByRole("button", { name: "常规设置" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "关于" })).toBeTruthy();
});
it("设置搜索框拥有独立可辨认外框", () => {
  render(<Sidebar />);
  expect(screen.getByRole("searchbox").closest(".settings-search-field")).toBeTruthy();
});
it("外观不再承载密度选择环境与版本", () => {
  render(<AppearanceSettings />);
  expect(screen.queryByText("信息密度")).toBeNull();
  expect(screen.queryByText("环境自检")).toBeNull();
  expect(screen.queryByText("程序版本")).toBeNull();
});
it("环境自检在常规内容中", () => {
  render(<PathsSettings />);
  expect(screen.getByText("环境自检")).toBeTruthy();
  expect(screen.getByRole("button", { name: "开始检查" })).toBeTruthy();
});
it("判定说明包含后端规则表", async () => {
  render(<About />);
  expect(await screen.findByText("本地规则夹具")).toBeTruthy();
});
