import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createScanProgressBatch, SCAN_PROGRESS_BATCH_MS } from "./scan-progress-batch";

describe("扫描进度事件合并", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("窗口内只发布最新一条推进事件", () => {
    const published: string[] = [];
    const batch = createScanProgressBatch<{ stage: { kind: string }; done: number }>(
      (item) => published.push(`${item.stage.kind}:${item.done}`),
    );
    batch.push({ stage: { kind: "reading-metadata" }, done: 1 });
    batch.push({ stage: { kind: "reading-metadata" }, done: 2 });
    batch.push({ stage: { kind: "reading-metadata" }, done: 3 });
    expect(published).toEqual([]);
    vi.advanceTimersByTime(SCAN_PROGRESS_BATCH_MS);
    expect(published).toEqual(["reading-metadata:3"]);
  });

  it("核心汇总、后置核验和复制立即发布", () => {
    const published: string[] = [];
    const batch = createScanProgressBatch<{ stage: { kind: string }; done?: number }>(
      (item) => published.push(item.stage.kind),
    );
    batch.push({ stage: { kind: "reading-metadata" }, done: 9 });
    batch.push({ stage: { kind: "finished" } });
    expect(published).toEqual(["finished"]);
    batch.push({ stage: { kind: "finalizing" } });
    batch.push({ stage: { kind: "copying-output" } });
    expect(published).toEqual(["finished", "finalizing", "copying-output"]);
  });

  it("dispose 后丢弃未发布事件", () => {
    const published: string[] = [];
    const batch = createScanProgressBatch<{ stage: { kind: string } }>(
      (item) => published.push(item.stage.kind),
    );
    batch.push({ stage: { kind: "reading-metadata" } });
    batch.dispose();
    vi.advanceTimersByTime(SCAN_PROGRESS_BATCH_MS * 2);
    expect(published).toEqual([]);
  });
});
