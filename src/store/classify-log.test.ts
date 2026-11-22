import { describe, expect, it } from "vitest";
import { ClassifyLogBuffer } from "./classify-log";
import type { ClassifyLogEntry } from "../lib/bridge";

const entry = (seq: number, message = `日志${seq}`): ClassifyLogEntry => ({
  run_id: 1,
  seq, elapsed_ms: seq, level: "info", category: "query", mod_id: "", file_name: "", source: "", message,
});

describe("PRF-39A30：日志序号索引", () => {
  it("乱序、重复与快照合并保留所有唯一序号及较新的实时内容", () => {
    const buffer = new ClassifyLogBuffer();
    for (const seq of [7, 2, 4, 2, 0]) buffer.add(entry(seq));
    buffer.merge([entry(2, "过期快照"), entry(1), entry(4)], 0);
    const state = buffer.snapshot();
    expect(state.classifyLog.map((e) => e.seq)).toEqual([0, 1, 2, 4, 7]);
    expect(state.classifyLog[2]?.message).toBe("日志2");
  });

  it("连续两万余条保持容量20000，重复与迟到旧记录不复活、不重复计数", () => {
    const buffer = new ClassifyLogBuffer();
    for (let seq = 20_049; seq >= 0; seq -= 1) buffer.add(entry(seq));
    buffer.merge([entry(0), entry(20_049)], 45);
    const state = buffer.snapshot();
    expect(state.classifyLog).toHaveLength(20_000);
    expect(state.classifyLog[0]?.seq).toBe(50);
    expect(state.classifyLog.at(-1)?.seq).toBe(20_049);
    expect(state.classifyLogDropped).toBe(50);
  });

  it("多批乱序与重复持续合并后，始终保留最高序号且不修改已发布数组", () => {
    const buffer = new ClassifyLogBuffer(40);
    const seen = new Set<number>();
    let previous: ClassifyLogEntry[] = [];
    let previousSeqs: number[] = [];
    for (let batch = 0; batch < 20; batch += 1) {
      for (let offset = 0; offset < 50; offset += 1) {
        const seq = ((batch * 50 + offset) * 137) % 1009;
        seen.add(seq);
        buffer.add(entry(seq));
        buffer.add(entry(seq));
      }
      const published = buffer.snapshot().classifyLog;
      expect(published.map((e) => e.seq)).toEqual([...seen].sort((a, b) => a - b).slice(-40));
      expect(previous.map((e) => e.seq)).toEqual(previousSeqs);
      previous = published;
      previousSeqs = published.map((e) => e.seq);
    }
  });

  it("高起始序号与缺口不被误计为丢弃，并支持跨批次乱序归并", () => {
    const buffer = new ClassifyLogBuffer(3);
    buffer.add(entry(100_003));
    buffer.add(entry(100_001));
    expect(buffer.snapshot().classifyLogDropped).toBe(0);
    buffer.add(entry(100_002));
    expect(buffer.snapshot().classifyLog.map((e) => e.seq)).toEqual([100_001, 100_002, 100_003]);
    buffer.add(entry(100_005));
    expect(buffer.snapshot().classifyLogDropped).toBe(1);
    expect(buffer.snapshot().classifyLog.map((e) => e.seq)).toEqual([100_002, 100_003, 100_005]);
  });

  it("离散区间预算耗尽降为下界，只有后端覆盖最高未知序号才恢复精确", () => {
    const buffer = new ClassifyLogBuffer(1, 2);
    buffer.add(entry(100));
    for (const seq of [10, 20, 30, 30, 10]) buffer.add(entry(seq));
    expect(buffer.snapshot().classifyLogDropped).toBe(2);
    expect(buffer.snapshot().classifyLogDroppedAtLeast).toBe(true);
    buffer.merge([], 21);
    expect(buffer.snapshot().classifyLogDropped).toBe(21);
    expect(buffer.snapshot().classifyLogDroppedAtLeast).toBe(true);
    buffer.merge([], 31);
    expect(buffer.snapshot().classifyLogDropped).toBe(31);
    expect(buffer.snapshot().classifyLogDroppedAtLeast).toBe(false);
  });

  it("后端确认前缀与随后本地淘汰的不重叠条目相加", () => {
    const buffer = new ClassifyLogBuffer(2);
    buffer.merge([entry(5), entry(6)], 5);
    buffer.add(entry(7));
    expect(buffer.snapshot().classifyLogDropped).toBe(6);
    buffer.add(entry(5));
    expect(buffer.snapshot().classifyLogDropped).toBe(6);
    buffer.merge([entry(6), entry(7)], 6);
    expect(buffer.snapshot().classifyLogDropped).toBe(6);
  });

  it("元数据确认后端淘汰前缀时，移除界面曾收到的旧记录并拒绝迟到副本", () => {
    const buffer = new ClassifyLogBuffer(4);
    for (const seq of [0, 1, 2]) buffer.add(entry(seq));
    expect(buffer.snapshot().classifyLog.map((item) => item.seq)).toEqual([0, 1, 2]);
    buffer.merge([], 2);
    expect(buffer.add(entry(1))).toBe(false);
    expect(buffer.snapshot()).toEqual({ classifyLog: [entry(2)], classifyLogDropped: 2, classifyLogDroppedAtLeast: false });
  });

  it("本地和后端淘汰计数不叠加重复计算", () => {
    const buffer = new ClassifyLogBuffer(3);
    for (let seq = 0; seq < 6; seq += 1) buffer.add(entry(seq));
    buffer.merge([entry(3), entry(4), entry(5)], 3);
    expect(buffer.snapshot()).toEqual({ classifyLog: [entry(3), entry(4), entry(5)], classifyLogDropped: 3, classifyLogDroppedAtLeast: false });
  });
});
