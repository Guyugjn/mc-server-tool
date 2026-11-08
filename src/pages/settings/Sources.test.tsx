import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useApp } from "../../store/app";
import { SourcesSettings } from "./Sources";
import * as api from "../../lib/bridge";

vi.mock("../../lib/bridge", () => ({ IN_TAURI: true, formatUserError: String, saveConfig: vi.fn() }));

const patch = vi.fn();
const realPatch = useApp.getState().patchConfig;
const sources = [
  { id: "minekuai", label: "麦块", enabled: true, order: 1, prerequisite: null, concurrency: 3 },
  { id: "modrinth", label: "Modrinth", enabled: true, order: 2, prerequisite: null, concurrency: 4 },
];

beforeEach(() => {
  patch.mockReset();
  useApp.setState({
    sources,
    config: { sources: [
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
