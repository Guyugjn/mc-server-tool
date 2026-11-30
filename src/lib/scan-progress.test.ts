import { describe, expect, it } from "vitest";
import { createScanProgress } from "./scan-progress";
import type { ScanStage } from "./types";

const reading = (done: number, total: number) => ({ kind: "reading-metadata" as const, done, total, current: "模组.jar" });
const online = (done: number, total: number) => ({ kind: "online-progress" as const, done, total });
const rechecking = (done: number, total: number) => ({ kind: "rechecking" as const, done, total });

function percent(scan: ReturnType<typeof createScanProgress>, stage: ScanStage, time: number) {
  return scan.update(stage, time)?.percent;
}

function estimate(scan: ReturnType<typeof createScanProgress>, done: number, time: number, total = 100) {
  return scan.update(online(done, total), time)?.eta;
}

describe("分类进度的真实计数", () => {
  it("真实计数到达之前无百分比，计数为零且总量已知时才显示 0", () => {
    const scan = createScanProgress(true, true);
    expect(percent(scan, { kind: "preparing" }, 0)).toBeNull();
    expect(percent(scan, { kind: "enumerating", found: 202 }, 1)).toBeNull();
    expect(percent(scan, reading(0, 202), 2)).toBe(0);
  });

  it("联网与复筛总量揭晓时不会重算已经显示的比例", () => {
    const scan = createScanProgress(true, true);
    expect(percent(scan, reading(101, 202), 0)).toBe(16.5);
    expect(percent(scan, reading(202, 202), 1_000)).toBe(33);
    expect(percent(scan, online(0, 10), 2_000)).toBe(33);
    expect(percent(scan, online(5, 10), 3_000)).toBe(49.5);
    expect(percent(scan, online(10, 10), 4_000)).toBe(66);
    expect(percent(scan, rechecking(0, 1), 5_000)).toBe(66);
    expect(percent(scan, rechecking(1, 1), 6_000)).toBe(99);
    expect(percent(scan, { kind: "finished", total: 202 }, 7_000)).toBe(99);
    expect(percent(scan, { kind: "finalizing", total: 202 }, 8_000)).toBe(99);
  });

  it("跳过阶段或核心汇总时不虚增，空目录一直不量化", () => {
    const scan = createScanProgress(true, true);
    expect(percent(scan, reading(4, 4), 0)).toBe(33);
    expect(percent(scan, online(0, 0), 500)).toBe(33);
    expect(percent(scan, { kind: "finished", total: 4 }, 1_000)).toBe(33);
    expect(percent(scan, { kind: "finalizing", total: 4 }, 2_000)).toBe(33);
    const empty = createScanProgress(false, false);
    expect(percent(empty, { kind: "enumerating", found: 0 }, 0)).toBeNull();
    expect(percent(empty, { kind: "finalizing", total: 0 }, 1)).toBeNull();
    const offline = createScanProgress(false, false);
    expect(percent(offline, reading(2, 4), 0)).toBe(49.5);
    expect(percent(offline, reading(4, 4), 1)).toBe(99);
    expect(offline.update(online(0, 0), 2)).toMatchObject({ percent: 99, eta: null, read: 4 });
  });

  it("拒绝迟到阶段、同阶段回退、过时采样与重复计数", () => {
    const scan = createScanProgress(true, true);
    scan.update(reading(4, 4), 10);
    scan.update(online(2, 4), 20);
    expect(scan.update(reading(3, 4), 25)).toBeNull();
    expect(scan.update(online(3, 4), 15)).toBeNull();
    expect(scan.update(online(1, 4), 25)).toBeNull();
    expect(scan.update(online(2, 4), 25)).toBeNull();
    expect(scan.update(online(2, 3), 25)).toBeNull();
    expect(scan.update(rechecking(0, 3), 30)).toMatchObject({ done: 0, read: 4 });
    expect(scan.update(online(4, 4), 35)).toBeNull();
  });

  it("复制不累计扫描计数且不会被迟到的核验回退", () => {
    const scan = createScanProgress(false, false);
    scan.update(reading(4, 4), 0);
    scan.update({ kind: "finalizing", total: 4 }, 1);
    expect(scan.update({ kind: "copying-output" }, 2)).toMatchObject({ read: 4, percent: 99, eta: null });
    expect(scan.update({ kind: "finalizing", total: 4 }, 3)).toBeNull();
    expect(scan.update({ kind: "copying-output" }, 4)).toBeNull();
  });
});

describe("分类阶段 ETA", () => {
  it("短突发与伪完成不能提前生成 ETA，阶段切换清除旧估计", () => {
    const scan = createScanProgress(true, true);
    expect(estimate(scan, 0, 0)).toMatchObject({ state: "sampling" });
    expect(estimate(scan, 20, 100)).toMatchObject({ state: "sampling" });
    expect(estimate(scan, 21, 1_500)).toMatchObject({ state: "sampling" });
    expect(estimate(scan, 22, 3_000)).toMatchObject({ state: "sampling" });
    expect(estimate(scan, 23, 4_500)).toMatchObject({ state: "estimated", remainingMs: 115_500 });
    expect(scan.update({ kind: "querying-source", done: 99, total: 100, provider_label: "样本" }, 6_000)).toBeNull();
    expect(scan.update({ kind: "retrying", attempt: 1, max: 3, current: "模组.jar" }, 7_000)).toBeNull();
    expect(scan.update(rechecking(0, 6), 8_000)?.eta).toMatchObject({ state: "sampling" });
  });

  it("正常采样经过中值和指数平滑；突发批次不会立即改写已发布估计", () => {
    const scan = createScanProgress(true, true);
    estimate(scan, 0, 0);
    estimate(scan, 2, 1_500);
    estimate(scan, 4, 3_000);
    expect(estimate(scan, 6, 4_500)).toMatchObject({ state: "estimated", remainingMs: 70_500 });
    expect(estimate(scan, 30, 5_999)).toMatchObject({ state: "estimated", remainingMs: 70_500 });
    expect(estimate(scan, 32, 6_000)).toMatchObject({ state: "estimated", remainingMs: 70_500 });
    expect(estimate(scan, 34, 7_500)).toMatchObject({ state: "estimated", remainingMs: 70_500 });
    expect(estimate(scan, 36, 9_000)).toMatchObject({ state: "estimated", remainingMs: 70_500 });
    expect(estimate(scan, 38, 10_500)).toMatchObject({ state: "estimated", remainingMs: 46_500 });
  });

  it("内部清除 ETA 的时刻与界面收到的截止时刻一致", () => {
    const scan = createScanProgress(true, false);
    estimate(scan, 0, 500);
    estimate(scan, 1, 2_000);
    estimate(scan, 2, 3_500);
    expect(estimate(scan, 3, 5_000)).toMatchObject({ state: "estimated", expiresAt: 20_000 });
    expect(estimate(scan, 4, 6_600)).toMatchObject({ state: "estimated", expiresAt: 22_000 });
    expect(estimate(scan, 5, 21_999)).toMatchObject({ state: "estimated" });
    const expired = createScanProgress(true, false);
    estimate(expired, 0, 500);
    estimate(expired, 1, 2_000);
    estimate(expired, 2, 3_500);
    estimate(expired, 3, 5_000);
    estimate(expired, 4, 6_600);
    expect(estimate(expired, 5, 22_000)).toMatchObject({ state: "sampling" });
  });

  it("断流与重试不续旧样本，恢复须重新采集，阶段完成不显示剩余", () => {
    const scan = createScanProgress(true, false);
    estimate(scan, 0, 0);
    estimate(scan, 1, 1_500);
    estimate(scan, 2, 3_000);
    expect(estimate(scan, 3, 4_500)).toMatchObject({ state: "estimated", expiresAt: 20_000 });
    expect(scan.update({ kind: "retrying", attempt: 2, max: 3, current: "模组.jar" }, 18_000)).toBeNull();
    expect(estimate(scan, 3, 20_000)).toBeUndefined();
    expect(estimate(scan, 4, 21_000)).toMatchObject({ state: "sampling", expiresAt: 36_000 });
    expect(estimate(scan, 5, 22_500)).toMatchObject({ state: "sampling" });
    expect(estimate(scan, 6, 24_000)).toMatchObject({ state: "sampling" });
    expect(estimate(scan, 7, 25_500)).toMatchObject({ state: "estimated" });
    expect(estimate(scan, 100, 28_000)).toBeNull();
  });
});
