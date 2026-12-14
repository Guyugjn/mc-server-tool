import type { StateCreator } from "zustand";
import type { AppState } from "./app-types";
import { createStoreRuntime } from "./runtime";

/** 全局唯一的 store 运行时；各域动作共享进行中请求、序号与待写句柄。 */
export const runtime = createStoreRuntime();

/** zustand 初始化器拿到的 set/get 类型，供域模块共享 store 访问。 */
export type AppSet = Parameters<StateCreator<AppState, [], []>>[0];
export type AppGet = () => AppState;

let access: { get: AppGet; set: AppSet } | null = null;

/** 在创建 store 时绑定；只由 app.ts 调用一次。 */
export function bindAppStore(get: AppGet, set: AppSet): void {
  access = { get, set };
}

/** 在域模块的辅助函数里读取或更新 store；未初始化即报错，避免静默空读。 */
export function appStore(): { get: AppGet; set: AppSet } {
  if (!access) throw new Error("应用状态尚未初始化");
  return access;
}

/** 登记一份必须等待完成的写入，配置落盘只等这里，不读取各域内部字段。 */
export function trackPendingWrite<T>(promise: Promise<T>): Promise<T> {
  runtime.config.pendingWrites.add(promise);
  const done = () => { runtime.config.pendingWrites.delete(promise); };
  void promise.then(done, done);
  return promise;
}
