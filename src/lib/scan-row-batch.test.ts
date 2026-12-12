import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createScanRowBatch, SCAN_ROW_BATCH_LIMIT, SCAN_ROW_BATCH_MS } from "./scan-row-batch";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

it("首条计时不被持续事件推迟，乱序与重复下标保留最后值", () => {
  const publish = vi.fn();
  const batch = createScanRowBatch<string>(publish);
  batch.pushBatch([[8, "旧值"]]);
  vi.advanceTimersByTime(30);
  batch.pushBatch([[1, "第一行"]]);
  batch.pushBatch([[8, "新值"]]);
  vi.advanceTimersByTime(SCAN_ROW_BATCH_MS - 31);
  expect(publish).not.toHaveBeenCalled();
  vi.advanceTimersByTime(1);
  expect([...publish.mock.calls[0]![0]]).toEqual([[8, "新值"], [1, "第一行"]]);
  expect(vi.getTimerCount()).toBe(0);
});

it("突发和同一行反复更新均在事件上限发布，不留下重复计时器", () => {
  const publish = vi.fn();
  const batch = createScanRowBatch<number>(publish);
  for (let i = 0; i < SCAN_ROW_BATCH_LIMIT; i++) batch.pushBatch([[0, i]]);
  expect(publish).toHaveBeenCalledTimes(1);
  expect(publish.mock.calls[0]![0].get(0)).toBe(SCAN_ROW_BATCH_LIMIT - 1);
  expect(vi.getTimerCount()).toBe(0);
});

it("手动 flush 恰好一次；dispose 丢弃尾部且永久拒绝新事件", () => {
  const publish = vi.fn();
  const batch = createScanRowBatch<number>(publish);
  batch.pushBatch([[2, 3]]);
  batch.flush();
  batch.flush();
  expect(publish).toHaveBeenCalledTimes(1);
  batch.pushBatch([[4, 5]]);
  batch.dispose();
  batch.pushBatch([[6, 7]]);
  batch.flush();
  vi.runAllTimers();
  expect(publish).toHaveBeenCalledTimes(1);
  expect(vi.getTimerCount()).toBe(0);
});

it("无效下标不分配稀疏数组或定时器", () => {
  const publish = vi.fn();
  const batch = createScanRowBatch<number>(publish);
  for (const index of [-1, NaN, 1.5, Infinity]) batch.pushBatch([[index, 1]]);
  expect(vi.getTimerCount()).toBe(0);
  expect(publish).not.toHaveBeenCalled();
});
