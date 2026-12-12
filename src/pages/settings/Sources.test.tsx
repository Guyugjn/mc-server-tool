import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { clearConfigSaveError, useApp } from "../../store/app";
import { SourcesSettings } from "./Sources";
import * as api from "../../lib/bridge";

vi.mock("../../lib/bridge", () => ({
  IN_TAURI: true,
  formatUserError: String,
  saveConfig: vi.fn(),
  getCurseForgeCredentialStatus: vi.fn(async () => ({ configured: false, scan_allowed: false })),
}));

const patch = vi.fn();
const realPatch = useApp.getState().patchConfig;
const realToggle = useApp.getState().toggleSource;
const sources = [
  { id: "minekuai", label: "麦块", enabled: true, order: 1, concurrency: 3, concurrency_min: 1, concurrency_max: 12, note: "公开中文来源", default_enabled: true, local: false, verdict_priority: "curated" as const, proxy_may_be_needed: false, may_require_verification: false },
  { id: "modrinth", label: "Modrinth", enabled: true, order: 2, concurrency: 4, concurrency_min: 1, concurrency_max: 12, note: "文件身份来源", default_enabled: true, local: false, verdict_priority: "verified" as const, proxy_may_be_needed: false, may_require_verification: false },
];

beforeEach(() => {
  patch.mockReset();
  clearConfigSaveError();
  useApp.setState({
    sources,
    config: { ui: { material: "frosted", glass: true, lightweight: false, background: { blur: 0.12, card_opacity: 0.62 } }, sources: [
      { id: "minekuai", enabled: true, order: 1, concurrency: null },
      { id: "modrinth", enabled: true, order: 2, concurrency: 4 },
    ] } as never,
    patchConfig: patch as never,
    toggleSource: vi.fn() as never,
    loadingConfig: false,
    configError: null,
  });
});
afterEach(cleanup);

it("实际开关和出厂标记分别读取后端数据，不按站点标识推断", () => {
  useApp.setState({ sources: [{ ...sources[0]!, default_enabled: false, proxy_may_be_needed: true, may_require_verification: true }] });
  render(<SourcesSettings />);
  expect(screen.getByText("已启用")).toBeTruthy();
  expect(screen.getByText("默认关闭")).toBeTruthy();
  expect(screen.getByText("可能需要代理")).toBeTruthy();
  expect(screen.getByText("可能遇到验证码")).toBeTruthy();
  expect(screen.getByText("公开中文来源")).toBeTruthy();
});

it.each([true, false])("来源开关等待权威保存结果，是否成功：%s", async (succeeds) => {
  let release!: () => void;
  let reject!: (error: Error) => void;
  vi.mocked(api.saveConfig).mockReset().mockImplementationOnce(() => new Promise((done, fail) => {
    release = done;
    reject = fail;
  }));
  useApp.setState({ patchConfig: realPatch, toggleSource: realToggle });
  render(<SourcesSettings />);
  const toggle = screen.getByRole("switch", { name: "启用 麦块" });
  fireEvent.click(toggle);
  let flushing!: Promise<void>;
  await act(async () => { flushing = useApp.getState().flushConfig(); });
  try {
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect((toggle as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole("status").textContent).toBe("正在保存设置…");
    expect(api.saveConfig).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ sources: expect.arrayContaining([
      expect.objectContaining({ id: "minekuai", enabled: false }),
    ]) }));
  } finally {
    await act(async () => {
      if (succeeds) release(); else reject(new Error("来源配置测试失败"));
      await flushing;
    });
  }
  expect(toggle.getAttribute("aria-checked")).toBe(String(!succeeds));
  expect((toggle as HTMLButtonElement).disabled).toBe(false);
  expect(screen.queryByRole("status")).toBeNull();
  if (!succeeds) expect(screen.getByText(/来源配置测试失败/)).toBeTruthy();
});

it("CurseForge 只显示身份核对，未配置密钥也能开启来源", async () => {
  const toggleSource = vi.fn(async () => {});
  useApp.setState({ toggleSource, sources: [{
    ...sources[1]!, id: "curseforge", label: "CurseForge", enabled: false,
    note: "网页核查无需密钥；官方指纹只核对文件身份。", verdict_priority: "hint",
    default_enabled: false, may_require_verification: true,
  }] });
  render(<SourcesSettings />);
  await act(async () => {});
  expect(screen.getByText("仅供核对")).toBeTruthy();
  expect(screen.queryByText("最高联网档")).toBeNull();
  expect(screen.getByText("可能遇到验证码")).toBeTruthy();
  expect(screen.getByText("网页核查无需密钥；官方指纹只核对文件身份。")).toBeTruthy();
  expect(screen.getByRole("checkbox", { name: "允许分类时使用此密钥查询官方文件指纹" }).hasAttribute("disabled")).toBe(true);
  fireEvent.click(screen.getByRole("switch", { name: "启用 CurseForge" }));
  expect(toggleSource).toHaveBeenCalledWith("curseforge", true);
});

it("本地名单加入来源列表并有独立开关，不显示联网并发", () => {
  const toggleSource = vi.fn(async () => {});
  useApp.setState({ toggleSource, sources: [...sources, {
    ...sources[0]!, id: "builtin-client-list", label: "内置客户端模组名单", local: true,
  }] });
  render(<SourcesSettings />);
  expect(screen.getByText("本地，不联网")).toBeTruthy();
  expect(screen.getAllByText("高优先级")).toHaveLength(2);
  expect(screen.getByText("最高联网档")).toBeTruthy();
  expect(screen.queryByRole("spinbutton", { name: "内置客户端模组名单 并发数" })).toBeNull();
  fireEvent.click(screen.getByRole("switch", { name: "启用 内置客户端模组名单" }));
  expect(toggleSource).toHaveBeenCalledWith("builtin-client-list", false);
});

describe("数据源并发", () => {
  it("显示各来源有效值，失焦只更新对应来源", async () => {
    render(<SourcesSettings />);
    const input = screen.getByRole("spinbutton", { name: "麦块 并发数" });
    expect((input as HTMLInputElement).value).toBe("3");
    expect((screen.getByRole("spinbutton", { name: "Modrinth 并发数" }) as HTMLInputElement).value).toBe("4");
    fireEvent.change(input, { target: { value: "12" } });
    expect(patch).not.toHaveBeenCalled();
    await act(async () => { fireEvent.blur(input); });
    const config = structuredClone(useApp.getState().config!);
    patch.mock.calls[0]![0](config);
    expect(config.sources.map((source) => source.concurrency)).toEqual([12, 4]);
  });

  it("有效输入经配置保存队列传递到后端", async () => {
    vi.mocked(api.saveConfig).mockReset().mockResolvedValue(undefined);
    useApp.setState({ patchConfig: realPatch });
    render(<SourcesSettings />);
    const input = screen.getByRole("spinbutton", { name: "麦块 并发数" });
    fireEvent.change(input, { target: { value: "8" } });
    await act(async () => { fireEvent.blur(input); await useApp.getState().flushConfig(); });
    expect(api.saveConfig).toHaveBeenCalledOnce();
    expect(vi.mocked(api.saveConfig).mock.calls[0]![0].sources[0]?.concurrency).toBe(8);
  });

  it("历史异常值按实际有效范围展示", () => {
    useApp.setState({ config: { sources: [{ id: "minekuai", enabled: true, order: 1, concurrency: 99 }] } as never });
    render(<SourcesSettings />);
    expect((screen.getByRole("spinbutton", { name: "麦块 并发数" }) as HTMLInputElement).value).toBe("12");
  });

  it("输入有效范围、历史值和提示跟随后端视图而非前端常量", async () => {
    useApp.setState({
      sources: [{ ...sources[0]!, concurrency_min: 2, concurrency_max: 5 }],
      config: { sources: [{ id: "minekuai", enabled: true, order: 1, concurrency: 99 }] } as never,
    });
    render(<SourcesSettings />);
    const input = screen.getByRole<HTMLInputElement>("spinbutton", { name: "麦块 并发数" });
    expect([input.min, input.max, input.value]).toEqual(["2", "5", "5"]);
    for (const value of ["1", "6"]) {
      fireEvent.change(input, { target: { value } });
      await act(async () => { fireEvent.blur(input); });
      expect(screen.getByRole("alert").textContent).toBe("请输入 2 至 5 的整数。");
    }
    expect(patch).not.toHaveBeenCalled();
    fireEvent.change(input, { target: { value: "2" } });
    await act(async () => { fireEvent.blur(input); });
    const config = structuredClone(useApp.getState().config!);
    patch.mock.calls[0]![0](config);
    expect(config.sources[0]?.concurrency).toBe(2);
  });

  it("允许暂时清空，失焦时提示而不保存", async () => {
    render(<SourcesSettings />);
    const input = screen.getByRole("spinbutton", { name: "麦块 并发数" });
    fireEvent.change(input, { target: { value: "" } });
    expect((input as HTMLInputElement).value).toBe("");
    expect(patch).not.toHaveBeenCalled();
    await act(async () => { fireEvent.blur(input); });
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(screen.getByRole("alert").textContent).toContain("1 至 12");
    expect(patch).not.toHaveBeenCalled();
  });

  it.each(["0", "13", "1.5", "-1"])("拒绝无效值 %s", async (value) => {
    render(<SourcesSettings />);
    const input = screen.getByRole("spinbutton", { name: "麦块 并发数" });
    fireEvent.change(input, { target: { value } });
    await act(async () => { fireEvent.blur(input); });
    expect(input.getAttribute("aria-invalid")).toBe("true");
    expect(patch).not.toHaveBeenCalled();
  });

  it("回车提交边界值，缺少旧来源项时补全配置", async () => {
    useApp.setState({ config: { sources: [] } as never });
    render(<SourcesSettings />);
    const input = screen.getByRole("spinbutton", { name: "麦块 并发数" });
    input.focus();
    fireEvent.change(input, { target: { value: "1" } });
    await act(async () => { fireEvent.keyDown(input, { key: "Enter" }); });
    const config = { sources: [] };
    patch.mock.calls[0]![0](config);
    expect(config.sources).toEqual([{ id: "minekuai", enabled: true, order: 1, concurrency: 1 }]);
  });
});
