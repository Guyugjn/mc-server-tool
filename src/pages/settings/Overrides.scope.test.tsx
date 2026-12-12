import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useApp } from "../../store/app";
import type { OverrideEntry } from "../../lib/types";
import { OverridesSettings } from "./Overrides";
import { overrideRecordKey } from "../../lib/override-scope";

vi.mock("../../lib/bridge", () => ({ IN_TAURI: true }));
vi.mock("../../i18n", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../i18n")>(),
  t: (key: string, params?: Record<string, unknown>) => {
    const labels: Record<string, string> = {
      "ov.scope.file": "当前文件",
      "ov.scope.versionLoader": "当前版本与加载器",
      "ov.scope.all": "全部版本",
      "ov.deleteOne": "删除这条改判",
      "ov.gotoResult": "定位结果",
      "ov.search": "搜索改判记录",
    };
    if (key === "ov.scope.context") return ` · ${params?.version} · ${params?.loader}`;
    if (key === "ov.scope.hash") return ` · SHA-256 ${params?.hash}`;
    return labels[key] ?? key;
  },
}));

const remove = vi.fn().mockResolvedValue(undefined);
const inspect = vi.fn();
const warn = vi.fn();
const hash = "a".repeat(64);
const entries: OverrideEntry[] = [
  { mod_id: "example", requirement: "both-sides", scope: "all", note: "通用记录", created_at: "2026-01-01", last_used_at: null },
  { mod_id: "example", requirement: "unresolved", scope: "version-loader", mod_version: "1.2.0", loader: "fabric", note: "版本记录", created_at: "2026-01-02", last_used_at: null },
  { mod_id: "example", requirement: "display-only", scope: "file", file_sha256: hash, note: "文件记录", created_at: "2026-01-03", last_used_at: null },
];

beforeEach(() => {
  vi.clearAllMocks();
  useApp.setState({
    config: { overrides: entries } as never,
    clearOverride: remove,
    clearAllOverrides: vi.fn().mockResolvedValue(undefined),
    notify: { success: vi.fn(), error: vi.fn(), warning: warn } as never,
    inspect,
    setModule: vi.fn(), setClassifyTab: vi.fn(), setFilter: vi.fn(), setSearch: vi.fn(),
    result: { profiles: [
      { id: "错误文件", mod_id: "example", version: "9", loader: "forge", file_sha256: "b".repeat(64) },
      { id: "正确文件", mod_id: "example", version: "1.2.0", loader: "fabric", file_sha256: hash },
    ] } as never,
    live: [],
  });
});
afterEach(cleanup);

function row(note: string) {
  const item = screen.getAllByRole("listitem").find((node) => within(node).queryByText(note));
  if (!item) throw new Error(`未找到改判记录：${note}`);
  return item;
}

describe("改判作用域设置页", () => {
  it("同标识三种记录并存且删除只传对应记录标识", () => {
    render(<OverridesSettings />);
    expect(screen.getAllByText("example")).toHaveLength(3);
    expect(screen.getByText("当前文件 · SHA-256 aaaaaaaaaaaa")).toBeTruthy();
    fireEvent.click(within(row("版本记录")).getByRole("button", { name: "删除这条改判" }));
    expect(remove).toHaveBeenCalledWith("example", JSON.stringify(["example", "version-loader", "1.2.0", "fabric"]));
  });

  it("文件记录定位比较完整摘要而不误跳同标识第一条", () => {
    render(<OverridesSettings />);
    fireEvent.click(within(row("文件记录")).getByRole("button", { name: "定位结果" }));
    expect(inspect).toHaveBeenCalledWith("正确文件");
  });

  it("文件缺摘要时不回退为同标识匹配", () => {
    useApp.setState({ result: { profiles: [{ id: "旧结果", mod_id: "example", version: "1.2.0", loader: "fabric" }] } as never });
    render(<OverridesSettings />);
    fireEvent.click(within(row("文件记录")).getByRole("button", { name: "定位结果" }));
    expect(inspect).not.toHaveBeenCalled();
    expect(warn).toHaveBeenCalledWith("ov.locateFailed");
  });

  it("搜索能按版本和摘要找到作用域记录", () => {
    render(<OverridesSettings />);
    const input = screen.getByPlaceholderText("搜索改判记录");
    fireEvent.change(input, { target: { value: "1.2.0" } });
    expect(screen.queryByText("文件记录")).toBeNull();
    expect(screen.getByText("版本记录")).toBeTruthy();
    fireEvent.change(input, { target: { value: "aaaaaaaa" } });
    expect(screen.queryByText("版本记录")).toBeNull();
    expect(screen.getByText("文件记录")).toBeTruthy();
  });

  it("旧无scope记录保留全版本身份", () => {
    const legacy = { mod_id: "legacy", requirement: "both-sides" } as OverrideEntry;
    expect(overrideRecordKey(legacy)).toBe(JSON.stringify(["legacy", "all"]));
    expect(overrideRecordKey({ ...entries[2]!, file_sha256: hash.toUpperCase() })).toBe(overrideRecordKey(entries[2]!));
  });

  it("清空确认先聚焦取消，说明影响范围，取消后恢复入口焦点", () => {
    const clearAll = useApp.getState().clearAllOverrides;
    render(<OverridesSettings />);
    fireEvent.click(screen.getByRole("button", { name: "ov.clearAll" }));
    const 取消 = screen.getByRole("button", { name: "common.cancel" });
    expect(document.activeElement).toBe(取消);
    const 确认 = screen.getByRole("button", { name: "ov.confirmClear" });
    expect(document.getElementById(确认.getAttribute("aria-describedby")!)?.textContent).toContain("ov.confirmClearScope");
    fireEvent.keyDown(取消, { key: "Escape" });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "ov.clearAll" }));
    expect(clearAll).not.toHaveBeenCalled();
  });
});
