import { describe, expect, it, vi } from "vitest";
import { createUiScaleApplier, normalizeUiScale } from "./ui-scale";

describe("整体界面缩放", () => {
  it.each([[undefined,100],[null,100],[NaN,100],[Infinity,100],["80",100],[10,75],[200,125],[89.6,90],[80,80]])("归一化 %s 为 %s", (输入,期望) => {
    expect(normalizeUiScale(输入)).toBe(期望);
  });
  it("转为原生比例，连续重复值不重复调用", async () => {
    const 应用=vi.fn(async (_比例:number)=>{});
    const 设置=createUiScaleApplier(应用);
    await 设置(90);await 设置(90);await 设置(80);
    expect(应用.mock.calls).toEqual([[0.9],[0.8]]);
  });
  it("原生调用串行，旧请求不能晚到覆盖新选择", async () => {
    let 完成!:()=>void;
    const 应用=vi.fn((_比例:number)=>new Promise<void>(resolve=>{完成=resolve;}));
    const 设置=createUiScaleApplier(应用);
    const 一=设置(80),二=设置(100);
    await Promise.resolve();expect(应用.mock.calls).toEqual([[0.8]]);
    完成();await 一;await Promise.resolve();expect(应用.mock.calls).toEqual([[0.8],[1]]);
    完成();await 二;
  });
  it("失败可见且不会阻断下一次重试，也不把失败比例当作已应用", async () => {
    const 应用=vi.fn(async (_比例:number)=>{}).mockRejectedValueOnce(new Error("原生失败"));
    const 设置=createUiScaleApplier(应用);
    await expect(设置(80)).rejects.toThrow("原生失败");
    await 设置(80);expect(应用).toHaveBeenCalledTimes(2);
  });
});
