/** 设置入口与内容归属的回归测试。 */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { Sidebar } from "../../components/Sidebar";
import { AppearanceSettings } from "./Appearance";
import { PathsSettings } from "./Paths";
import { About } from "../About";
import { Settings } from "../Settings";
import { useApp } from "../../store/app";
import { t } from "../../i18n";
import { cacheInfo, clientListStatus, defaultRules, openPath } from "../../lib/bridge";

vi.mock("../../lib/bridge", () => ({
  IN_TAURI: true,
  saveConfig: vi.fn(async () => {}),
  formatUserError: (e: unknown) => String(e),
  defaultRules: vi.fn(async () => ({ client_entrypoint_hints: [], rows: [{ order: 1, id: "本地规则夹具", description: "", condition: "测试条件", requirement: "unresolved", verdict: "待确认" }] })),
  cacheInfo: vi.fn(async () => ({ dir: "", entries: 0, bytes: 0, ttl_secs: 259200 })),
  clientListStatus: vi.fn(async () => ({ active: 0, excepted: 0, source: "builtin" })),
  openOutputRoot: vi.fn(), openPath: vi.fn(),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

beforeEach(() => {
  vi.clearAllMocks();
  useApp.setState({
    module: "settings", settingsTab: "sources", settingsTarget: null, result: null, selfCheck: null, appInfo: null,
    config: {
      ui: { theme: "light", density: "comfortable", skin: "paper", material: "frosted", glass: true, background: { enabled: false, file: null, fit: "cover", opacity: 0.85, dim: 0.28, blur: 0.12, card_opacity: 0.62, backdrop_blur: 0 } },
       paths: {}, sources: [], scan: { retries: 2 }, recheck: { enabled: false }, overrides: [], cache_ttl_secs: 259200,
    } as never,
  });
});
afterEach(cleanup);

it("分类主标题与结果标签分别命名", () => {
  expect(t("classify.title")).toBe("分类模组");
  expect(t("classify.tab.results")).toBe("分类结果");
});
it("设置导航不放规则独立入口，保留环境、目录与关于", () => {
  render(<Sidebar />);
  expect(screen.queryByRole("button", { name: "判定规则" })).toBeNull();
  expect(screen.getByRole("button", { name: t("settings.tab.paths") })).toBeTruthy();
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
it("环境自检在环境与目录内容中", () => {
  render(<PathsSettings />);
  expect(screen.getByText("环境自检")).toBeTruthy();
  expect(screen.getByRole("button", { name: "开始检查" })).toBeTruthy();
});
it("判定说明包含后端规则表并明确区分出厂与生效配置", async () => {
  render(<About />);
  expect(await screen.findByText("本地规则夹具")).toBeTruthy();
  expect(screen.getByText("这是内置规则的只读说明；不会显示手动配置过的规则或词表。")).toBeTruthy();
  expect(screen.queryByText(/当前生效的词表/)).toBeNull();
});

it("扫描设置先显示常用项，搜索规则后才展开并读取后端规则表", async () => {
  useApp.setState({ settingsTab: "scan" });
  render(<><Sidebar /><Settings /></>);
  const 说明 = await screen.findByText(t("classify.tab.about"), { selector: "summary" }, { timeout: 10000 });
  expect(说明.closest("details")?.open).toBe(false);
  expect(cacheInfo).toHaveBeenCalledTimes(1);
  expect(clientListStatus).toHaveBeenCalledTimes(1);
  expect(defaultRules).not.toHaveBeenCalled();
  const 搜索 = screen.getByRole("searchbox");
  fireEvent.change(搜索, { target: { value: "规则" } });
  fireEvent.click(screen.getByRole("button", { name: t("rules.title") }));
  expect(说明.closest("details")?.open).toBe(true);
  expect(document.activeElement).toBe(说明);
  expect(await screen.findByText("本地规则夹具", undefined, { timeout: 10000 })).toBeTruthy();
  await act(async () => { fireEvent.click(说明); });
  expect(说明.closest("details")?.open).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: t("rules.title") }));
  expect(说明.closest("details")?.open).toBe(true);
  expect(defaultRules).toHaveBeenCalledTimes(1);
});

it("从设置中定位程序日志不打开外部目录，必须再点击按钮", async () => {
  useApp.setState({ settingsTab: "paths", appInfo: { data_dir: "D:/隔离数据" } as never });
  render(<><Sidebar /><Settings /></>);
  const 搜索 = screen.getByRole("searchbox");
  fireEvent.change(搜索, { target: { value: "日志" } });
  fireEvent.click(screen.getByRole("button", { name: t("paths.logs.title") }));
  const 目录 = await screen.findByRole("group", { name: t("paths.logs.title") });
  await waitFor(() => expect(document.activeElement).toBe(目录));
  expect(openPath).not.toHaveBeenCalled();
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: t("paths.logs.open") })); });
  expect(openPath).toHaveBeenCalledExactlyOnceWith("D:/隔离数据/logs");
});

it("从规则读取失败处重新读取，不需要离开设置", async () => {
  vi.mocked(defaultRules).mockRejectedValueOnce(new Error("规则读取失败夹具"));
  render(<About />);
  expect((await screen.findByRole("alert")).textContent).toContain("规则读取失败夹具");
  fireEvent.click(screen.getByRole("button", { name: t("common.retry") }));
  expect(await screen.findByText("本地规则夹具")).toBeTruthy();
  expect(defaultRules).toHaveBeenCalledTimes(2);
});
