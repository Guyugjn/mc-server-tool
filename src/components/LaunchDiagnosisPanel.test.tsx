import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { LaunchDiagnosisPanel } from "./LaunchDiagnosisPanel";
import { copyToClipboard } from "../lib/bridge";
import type { LaunchDiagnosis } from "../lib/types";

vi.mock("../lib/bridge", () => ({ copyToClipboard: vi.fn() }));
vi.mock("./motion", () => ({
  MotionButton: ({ children, ...props }: React.ButtonHTMLAttributes<HTMLButtonElement>) => <button {...props}>{children}</button>,
}));

const diagnosis = (extra: Partial<LaunchDiagnosis> = {}): LaunchDiagnosis => ({
  kind: "客户端类被服务端加载", title: "客户端类被服务端加载", summary: "客户端类加载失败",
  advice: "请人工核对责任模组与依赖", highlights: ["NoClassDefFoundError: net/minecraft/client/Minecraft"],
  mods: ["example"], log_text: "完整日志原文", log_path: "D:/输出/启动验证日志-一.txt", ...extra,
});

beforeEach(() => vi.mocked(copyToClipboard).mockReset().mockResolvedValue());
afterEach(cleanup);

describe("开服失败候选证据", () => {
  it("旧诊断未带候选和警告仍正常显示", () => {
    render(<LaunchDiagnosisPanel diagnosis={diagnosis()} onOpenLog={vi.fn()} onDismiss={vi.fn()} />);
    expect(screen.getByText("客户端类加载失败")).toBeTruthy();
    expect(screen.queryByText("Mixin 候选定位")).toBeNull();
    expect(screen.queryByText("诊断限制与警告")).toBeNull();
  });

  it("展示候选及读取限制，复制报告保留对应证据但不提供自动删除操作", async () => {
    render(<LaunchDiagnosisPanel diagnosis={diagnosis({
      mixin_candidates: [{ file_name: "示例.jar", config_path: "client/example.mixins.json", match_kind: "mixin-class", matched: "example.mixin.ScreenMixin", rationale: "日志完整类名与归档配置一致，仅供人工核对" }],
      warnings: ["某个归档超限，定位结果可能不完整"],
    })} onOpenLog={vi.fn()} onDismiss={vi.fn()} />);
    expect(screen.getByText("示例.jar")).toBeTruthy();
    expect(screen.getByText("client/example.mixins.json")).toBeTruthy();
    expect(screen.getByText("example.mixin.ScreenMixin")).toBeTruthy();
    expect(screen.getByText(/不自动改判或删除模组/)).toBeTruthy();
    expect(screen.getByText("某个归档超限，定位结果可能不完整")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /删除|自动修复|改判/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "复制诊断报告" }));
    await waitFor(() => expect(copyToClipboard).toHaveBeenCalledOnce());
    const call = vi.mocked(copyToClipboard).mock.calls[0];
    if (!call) throw new Error("必须调用复制接口");
    const report = call[0];
    for (const evidence of ["示例.jar", "client/example.mixins.json", "example.mixin.ScreenMixin", "仅供人工核对", "某个归档超限", "完整日志原文"]) {
      expect(report).toContain(evidence);
    }
  });

  it("只复制日志仍保持原文，打开路径与关闭操作维持原契约", async () => {
    const open = vi.fn();
    const dismiss = vi.fn();
    render(<LaunchDiagnosisPanel diagnosis={diagnosis()} onOpenLog={open} onDismiss={dismiss} />);
    fireEvent.click(screen.getByRole("button", { name: "复制日志全文" }));
    await waitFor(() => expect(copyToClipboard).toHaveBeenCalledWith("完整日志原文"));
    fireEvent.click(screen.getByRole("button", { name: "打开日志文件" }));
    fireEvent.click(screen.getByRole("button", { name: "关闭" }));
    expect(open).toHaveBeenCalledOnce();
    expect(dismiss).toHaveBeenCalledOnce();
  });

  it("未知候选类型不崩溃并按纯文本显示，复制失败展开可手选日志", async () => {
    vi.mocked(copyToClipboard).mockRejectedValueOnce(new Error("复制失败"));
    render(<LaunchDiagnosisPanel diagnosis={diagnosis({ mixin_candidates: [{ file_name: "<img>.jar", config_path: "x.json", match_kind: "future-kind", matched: "<script>不执行</script>", rationale: "候选说明" }] })} onOpenLog={vi.fn()} onDismiss={vi.fn()} />);
    expect(screen.getByText("<script>不执行</script>")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "复制诊断报告" }));
    await waitFor(() => expect(screen.getByText("完整日志原文")).toBeTruthy());
  });
});
