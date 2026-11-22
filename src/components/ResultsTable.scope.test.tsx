import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DetailPanel } from "./ResultsTable";
import { useApp } from "../store/app";
import type { Config, ModProfile, OverrideEntry } from "../lib/types";
import { overrideRecordKey } from "../lib/override-scope";

const setOverride = vi.fn().mockResolvedValue(undefined);
const clearOverride = vi.fn().mockResolvedValue(undefined);
function profile(over: Partial<ModProfile> = {}): ModProfile {
  return {
    id: "scope-file", mod_id: "example", version: "1.2", loader: "fabric", file_sha256: "a".repeat(64),
    file_name: "example.jar", file_path: "D:/scope/example.jar", file_size: 1, display_name: "测试模组", description: "",
    metadata_origin: null, descriptor_read: true, warnings: [], nested_jars: 0, declared_environment: null, entrypoints: [], dependency_sides: [],
    readable: true, read_error: null, overridden: false, verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [] }, ...over,
  };
}
function record(over: Partial<OverrideEntry> = {}): OverrideEntry {
  return { mod_id: "example", requirement: "display-only", note: "当前作用域备注", created_at: "", last_used_at: null, ...over };
}
beforeEach(() => {
  setOverride.mockClear(); clearOverride.mockClear();
  useApp.setState({ setOverride, clearOverride, config: { overrides: [] } as unknown as Config });
});
afterEach(cleanup);

describe("详情改判作用域", () => {
  it("默认版本加载器范围并传递当前档案上下文", async () => {
    const p = profile();
    render(<DetailPanel profile={p} onClose={() => {}} />);
    expect((screen.getByRole("combobox", { name: "改判适用范围" }) as HTMLSelectElement).value).toBe("version-loader");
    fireEvent.click(screen.getByRole("button", { name: /^仅客户端$/ }));
    await waitFor(() => expect(setOverride).toHaveBeenCalledWith("example", "display-only", "", {
      scope: "version-loader", mod_version: "1.2", loader: "fabric", file_sha256: "a".repeat(64), profile_id: "scope-file",
    }));
  });

  it("可明确改判为服务端可选而非待确认", async () => {
    render(<DetailPanel profile={profile()} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "服务端可选" }));
    await waitFor(() => expect(setOverride).toHaveBeenCalledWith("example", "server-optional", "", expect.objectContaining({ scope: "version-loader" })));
  });

  it.each(["file", "all"])("允许明确选择 %s 范围", async (scope) => {
    render(<DetailPanel profile={profile()} onClose={() => {}} />);
    fireEvent.change(screen.getByRole("combobox", { name: "改判适用范围" }), { target: { value: scope } });
    fireEvent.click(screen.getByRole("button", { name: /^两端都需要$/ }));
    await waitFor(() => expect(setOverride.mock.calls[0]![3].scope).toBe(scope));
  });

  it("已有宽范围结论时，点击同档按所选文件范围新建记录，不撤销宽范围", async () => {
    const broad = record({ scope: "all", note: "宽范围备注" });
    useApp.setState({ config: { overrides: [broad] } as unknown as Config });
    const p = profile();
    render(<DetailPanel profile={{ ...p, overridden: true, verdict: { ...p.verdict, requirement: "display-only" } }} onClose={() => {}} />);
    expect(screen.getByText(/当前生效.*全部版本/)).toBeTruthy();
    fireEvent.change(screen.getByRole("combobox", { name: "改判适用范围" }), { target: { value: "file" } });
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("");
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "新档案备注" } });
    fireEvent.click(screen.getByRole("button", { name: /^仅客户端$/ }));
    await waitFor(() => expect(setOverride).toHaveBeenCalledWith("example", "display-only", "新档案备注", expect.objectContaining({ scope: "file", file_sha256: "a".repeat(64) })));
    expect(clearOverride).not.toHaveBeenCalled();
  });

  it("按较宽范围保存同档时读写该范围的备注并提示精确记录仍生效", async () => {
    const exact = record({ scope: "file", file_sha256: "a".repeat(64) });
    const broad = record({ scope: "all", note: "宽范围备注" });
    useApp.setState({ config: { overrides: [broad, exact] } as unknown as Config });
    const p = profile();
    render(<DetailPanel profile={{ ...p, overridden: true, verdict: { ...p.verdict, requirement: "display-only" } }} onClose={() => {}} />);
    fireEvent.change(screen.getByRole("combobox", { name: "改判适用范围" }), { target: { value: "all" } });
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("宽范围备注");
    fireEvent.click(screen.getByRole("button", { name: /^仅客户端$/ }));
    expect((await screen.findByRole("status")).textContent).toMatch(/已保存.*全部版本.*仍以.*仅当前文件/);
    expect(setOverride).toHaveBeenCalledWith("example", "display-only", "宽范围备注", expect.objectContaining({ scope: "all" }));
    expect(clearOverride).not.toHaveBeenCalled();
  });

  it("显式撤销只传当前生效精确记录的键，不受下拉范围影响", async () => {
    const exact = record({ scope: "file", file_sha256: "a".repeat(64) });
    const broad = record({ scope: "all", note: "宽范围备注" });
    useApp.setState({ config: { overrides: [broad, exact] } as unknown as Config });
    const p = profile();
    render(<DetailPanel profile={{ ...p, overridden: true, verdict: { ...p.verdict, requirement: "display-only" } }} onClose={() => {}} />);
    const select = screen.getByRole("combobox", { name: "改判适用范围" });
    fireEvent.change(select, { target: { value: "file" } });
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("当前作用域备注");
    fireEvent.change(select, { target: { value: "all" } });
    await waitFor(() => expect(screen.getByRole("button", { name: /撤销.*仅当前文件/ })).toBeTruthy());
    fireEvent.click(screen.getByRole("button", { name: /撤销.*仅当前文件/ }));
    await waitFor(() => expect(clearOverride).toHaveBeenCalledWith("example", overrideRecordKey(exact)));
    expect(clearOverride).toHaveBeenCalledOnce();
    expect(setOverride).not.toHaveBeenCalled();
  });

  it("点击自动判定的当前档位会建立范围记录而非撤销其他记录", async () => {
    render(<DetailPanel profile={profile()} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: /^待确认$/ }));
    await waitFor(() => expect(setOverride).toHaveBeenCalledOnce());
    expect(clearOverride).not.toHaveBeenCalled();
  });
});
