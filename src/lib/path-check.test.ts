import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./bridge", () => ({ probePath: vi.fn() }));
import { probePath } from "./bridge";
import { answerPathPrompt, checkPath, confirmPathAction, getPathPrompt, invalidatePathCheck } from "./path-check";

const mock = vi.mocked(probePath);
const warning = { severity: "warning" as const, message: "疑似误选", suggested_path: "D:/实例/mods", can_continue: true };

beforeEach(() => {
  mock.mockReset();
  answerPathPrompt(false);
  for (const scope of ["test", "java-test"]) invalidatePathCheck(scope);
});

describe("统一路径检查", () => {
  it("疑似误选展示建议，继续后相同路径不重复询问", async () => {
    mock.mockResolvedValue(warning);
    const first = checkPath("D:/实例", "mods", { scope: "test" });
    await Promise.resolve();
    expect(getPathPrompt()?.result.suggested_path).toBe("D:/实例/mods");
    answerPathPrompt(true);
    expect(await first).toBe(true);
    expect(await checkPath("D:/实例", "mods", { scope: "test" })).toBe(true);
    expect(getPathPrompt()).toBeNull();
  });
  it("危险路径不能通过继续确认", async () => {
    mock.mockResolvedValue({ severity: "error", message: "危险路径", suggested_path: null, can_continue: false });
    const result = checkPath("D:/", "output", { scope: "test" });
    await Promise.resolve();
    answerPathPrompt(true);
    expect(await result).toBe(false);
  });
  it("变更后的路径使较慢响应无效", async () => {
    let finish!: (value: typeof warning) => void;
    mock.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    mock.mockResolvedValueOnce({ severity: "ok", message: "", suggested_path: null, can_continue: true });
    const old = checkPath("旧路径", "mods", { scope: "test" });
    expect(await checkPath("新路径", "mods", { scope: "test" })).toBe(true);
    finish(warning);
    expect(await old).toBe(false);
    expect(getPathPrompt()).toBeNull();
  });
  it("输入变更关闭旧提示并禁止旧路径继续", async () => {
    mock.mockResolvedValue(warning);
    const result = checkPath("旧路径", "output", { scope: "test" });
    await Promise.resolve();
    invalidatePathCheck("test");
    expect(await result).toBe(false);
    expect(getPathPrompt()).toBeNull();
  });
  it("选中 Java 的执行需要用户确认，取消不执行", async () => {
    const action = confirmPathAction("java.exe", "将运行选中的程序", "java-test");
    expect(getPathPrompt()?.result.message).toContain("运行");
    answerPathPrompt(false);
    expect(await action).toBe(false);
  });
});
