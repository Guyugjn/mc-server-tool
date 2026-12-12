import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { idleTask, type Config } from "../lib/types";
vi.mock("../lib/bridge", () => ({
  IN_TAURI:false, saveConfig:vi.fn(async()=>{}), getAppInfo:vi.fn(async()=>({})), loadConfig:vi.fn(), loadLastResult:vi.fn(async()=>null),
  resetAppearanceConfig:vi.fn(), formatUserError:(错误:unknown)=>String(错误),
}));
vi.mock("../lib/ui-scale", async (原始) => ({...(await 原始<typeof import("../lib/ui-scale")>()), applyUiScale:vi.fn(async()=>{})}));
import * as api from "../lib/bridge";
import { applyUiScale } from "../lib/ui-scale";
import { pendingSaveState, useApp } from "./app";

const 初始 = {ui:{theme:"light",density:"compact",skin:"paper",material:"frosted",glass:true,lightweight:false,first_run_done:true,scale_percent:100,compact_layout:true,background:{enabled:false,file:null,fit:"cover",opacity:1,dim:0.1,blur:0.12,card_opacity:0.62,backdrop_blur:0}},paths:{},overrides:[]} as unknown as Config;
const 原背景=useApp.getState().refreshBackground;
function 延迟(){let 完成!:()=>void;const promise=new Promise<void>(resolve=>{完成=resolve;});return {promise,完成};}
function 延迟配置(){let 完成!:(value:Config['ui'])=>void;let 失败!:(error:Error)=>void;const promise=new Promise<Config['ui']>((resolve,reject)=>{完成=resolve;失败=reject;});return {promise,完成,失败};}
beforeEach(()=>{
  vi.useFakeTimers();vi.clearAllMocks();vi.mocked(applyUiScale).mockResolvedValue();vi.mocked(api.saveConfig).mockResolvedValue();
  useApp.setState({config:structuredClone(初始),configError:null,loadingConfig:false,notices:[],scanTask:idleTask(),refreshBackground:vi.fn(async()=>{})});
});
afterEach(async()=>{await useApp.getState().flushConfig();vi.useRealTimers();useApp.setState({refreshBackground:原背景});});

it("应用成功后保存选择，关闭等待包含在途原生应用", async()=>{
  const 原生=延迟();vi.mocked(applyUiScale).mockReturnValueOnce(原生.promise);
  const 修改=useApp.getState().setUiScale(80);
  expect(pendingSaveState().hasPending).toBe(true);expect(useApp.getState().config?.ui.scale_percent).toBe(100);
  const 冲刷=useApp.getState().flushConfig();原生.完成();await vi.runAllTimersAsync();await Promise.all([修改,冲刷]);
  expect(useApp.getState().config?.ui.scale_percent).toBe(80);expect(api.saveConfig).toHaveBeenCalledWith(expect.objectContaining({ui:expect.objectContaining({scale_percent:80})}));
});
it("原生失败不保存未生效值并恢复保留配置比例",async()=>{
  vi.mocked(applyUiScale).mockRejectedValueOnce(new Error("权限拒绝"));
  await expect(useApp.getState().setUiScale(80)).rejects.toThrow("权限拒绝");
  expect(useApp.getState().config?.ui.scale_percent).toBe(100);expect(api.saveConfig).not.toHaveBeenCalled();expect(applyUiScale).toHaveBeenLastCalledWith(100);
});
it("连续选择仅保存最后一次，旧完成不回写",async()=>{
  const 原生=延迟();vi.mocked(applyUiScale).mockReturnValueOnce(原生.promise);
  const 旧=useApp.getState().setUiScale(80);const 新=useApp.getState().setUiScale(100);
  原生.完成();await vi.runAllTimersAsync();await Promise.all([旧,新]);
  expect(useApp.getState().config?.ui.scale_percent).toBe(100);expect(api.saveConfig).toHaveBeenCalledTimes(1);
});
it("旧成功新失败仍恢复持久比例而不留下旧未保存缩放",async()=>{
  const 原生=延迟();vi.mocked(applyUiScale).mockReturnValueOnce(原生.promise).mockRejectedValueOnce(Error("原生失败"));
  const 旧=useApp.getState().setUiScale(80);const 新=useApp.getState().setUiScale(100);
  const 失败=expect(新).rejects.toThrow("原生失败");原生.完成();await 失败;await 旧;
  expect(useApp.getState().config?.ui.scale_percent).toBe(100);expect(applyUiScale).toHaveBeenLastCalledWith(100);expect(api.saveConfig).not.toHaveBeenCalled();
});
it("保存失败恢复原配置并重新应用保留比例",async()=>{
  vi.mocked(api.saveConfig).mockRejectedValueOnce(new Error("磁盘不可写"));
  const 修改=useApp.getState().setUiScale(80);await vi.runAllTimersAsync();await 修改;
  expect(useApp.getState().config?.ui.scale_percent).toBe(100);expect(applyUiScale).toHaveBeenLastCalledWith(100);expect(useApp.getState().configError).toContain("磁盘不可写");
});
it("初始化恢复保存比例",async()=>{
  const 配置=structuredClone(初始);配置.ui.scale_percent=80;vi.mocked(api.loadConfig).mockResolvedValue({config:配置,sources:[]});
  useApp.setState({config:null});await useApp.getState().init();expect(applyUiScale).toHaveBeenCalledWith(80);expect(useApp.getState().config?.ui.scale_percent).toBe(80);
});
it("整体恢复外观应用后端的100%紧凑默认",async()=>{
  const 配置=structuredClone(初始);配置.ui.scale_percent=80;useApp.setState({config:配置});vi.mocked(api.resetAppearanceConfig).mockResolvedValue(structuredClone(初始.ui));
  await useApp.getState().resetAppearance();expect(useApp.getState().config?.ui.scale_percent).toBe(100);expect(applyUiScale).toHaveBeenCalledWith(100);
});
it("恢复默认期间后选比例优先，关闭等待完整保存且不死锁",async()=>{
  const 请求=延迟配置();vi.mocked(api.resetAppearanceConfig).mockReturnValueOnce(请求.promise);
  const 重置=useApp.getState().resetAppearance();await vi.waitFor(()=>expect(api.resetAppearanceConfig).toHaveBeenCalled());
  const 修改=useApp.getState().setUiScale(110);const 冲刷=useApp.getState().flushConfig();
  请求.完成(structuredClone(初始.ui));await vi.runAllTimersAsync();await Promise.all([重置,修改,冲刷]);
  expect(useApp.getState().config?.ui.scale_percent).toBe(110);expect(applyUiScale).toHaveBeenLastCalledWith(110);
  expect(vi.mocked(api.saveConfig).mock.calls.at(-1)?.[0].ui.scale_percent).toBe(110);expect(pendingSaveState().hasPending).toBe(false);
});
it("切换两种布局保留原生缩放并保存布局",async()=>{
  const 配置=structuredClone(初始);配置.ui.scale_percent=80;配置.ui.compact_layout=false;useApp.setState({config:配置});
  const 紧凑=useApp.getState().setCompactLayout(true);await vi.runAllTimersAsync();await 紧凑;
  expect(useApp.getState().config?.ui).toMatchObject({scale_percent:80,compact_layout:true});
  expect(document.documentElement.dataset.compactLayout).toBe('true');
  const 标准=useApp.getState().setCompactLayout(false);await vi.runAllTimersAsync();await 标准;
  expect(useApp.getState().config?.ui).toMatchObject({scale_percent:80,compact_layout:false});
  expect(document.documentElement.dataset.compactLayout).toBe('false');
  expect(applyUiScale).not.toHaveBeenCalled();
});
it("紧凑布局保存失败恢复原布局与缩放",async()=>{
  const 配置=structuredClone(初始);配置.ui.scale_percent=80;配置.ui.compact_layout=false;useApp.setState({config:配置});
  vi.mocked(api.saveConfig).mockRejectedValueOnce(Error('写入失败'));
  const 修改=useApp.getState().setCompactLayout(true);await vi.runAllTimersAsync();await 修改;
  expect(useApp.getState().config?.ui).toMatchObject({scale_percent:80,compact_layout:false});
  expect(document.documentElement.dataset.compactLayout).toBe('false');expect(applyUiScale).not.toHaveBeenCalled();
});
it("旧布局保存失败叠加新缩放拒绝，排版与原生比例仍跟随最终配置",async()=>{
  const 配置=structuredClone(初始);配置.ui.scale_percent=90;配置.ui.compact_layout=false;useApp.setState({config:配置});
  let 保存失败!:(error:Error)=>void;vi.mocked(api.saveConfig).mockReturnValueOnce(new Promise<void>((_,reject)=>{保存失败=reject;}));
  const 旧=useApp.getState().setCompactLayout(true);await vi.advanceTimersByTimeAsync(350);
  expect(document.documentElement.dataset.compactLayout).toBe('true');
  vi.mocked(applyUiScale).mockRejectedValueOnce(Error('原生拒绝'));
  await expect(useApp.getState().setUiScale(80)).rejects.toThrow('原生拒绝');
  保存失败(Error('写盘失败'));await 旧;
  expect(useApp.getState().config?.ui.compact_layout).toBe(false);expect(document.documentElement.dataset.compactLayout).toBe('false');expect(useApp.getState().config?.ui.scale_percent).toBe(90);expect(applyUiScale).toHaveBeenLastCalledWith(90);
});
it("后端重置失败恢复此前比例且不显示成功",async()=>{
  const 配置=structuredClone(初始);配置.ui.scale_percent=80;useApp.setState({config:配置});vi.mocked(api.resetAppearanceConfig).mockRejectedValueOnce(Error("写盘失败"));
  await expect(useApp.getState().resetAppearance()).rejects.toThrow("写盘失败");expect(useApp.getState().config?.ui.scale_percent).toBe(80);expect(applyUiScale).toHaveBeenLastCalledWith(80);
  expect(useApp.getState().notices.some(项=>项.level==='success')).toBe(false);
});
it("重置原生失败时不调用后端重置，也不显示成功",async()=>{
  vi.mocked(applyUiScale).mockRejectedValueOnce(Error("权限失败"));
  await expect(useApp.getState().resetAppearance()).rejects.toThrow("权限失败");expect(api.resetAppearanceConfig).not.toHaveBeenCalled();
  expect(useApp.getState().notices.some(项=>项.level==='success')).toBe(false);
});
