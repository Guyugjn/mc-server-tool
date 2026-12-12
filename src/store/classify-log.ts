import type { ClassifyLogEntry } from "../lib/bridge";

export const CLASSIFY_LOG_RENDER_LIMIT = 500;
const PAGE_SIZE = 128;

export interface ClassifyLogView {
  count: number;
  latest: () => ClassifyLogEntry[];
}

export const EMPTY_CLASSIFY_LOG = { count: 0, latest: () => [] } satisfies ClassifyLogView;
export type ClassifyLogState = ClassifyLogView | ClassifyLogEntry[];

export function classifyLogView(value: ClassifyLogState): ClassifyLogView {
  if (Array.isArray(value)) {
    return { count: value.length, latest: () => value.slice(-CLASSIFY_LOG_RENDER_LIMIT).reverse() };
  }
  return value;
}

/** 日志按序号索引；仅发布批次时排序，容量淘汰使用最小堆。 */
export class ClassifyLogBuffer {
  private readonly entries = new Map<number, ClassifyLogEntry>();
  private readonly heap: number[] = [];
  private readonly pending = new Map<number, ClassifyLogEntry>();
  private readonly pages = new Map<number, ClassifyLogEntry[]>();
  private oldestPublished = -Infinity;
  private view: ClassifyLogView = EMPTY_CLASSIFY_LOG;
  private problems = 0;
  private floor = -Infinity;
  private localDropped = 0;
  private remoteDropped = 0;
  private discardedRanges: [number, number][] = [];
  private droppedAtLeast = false;
  private highestDiscarded = -1;

  constructor(private readonly limit = 20_000, private readonly rangeLimit = 20_000) {}

  add(entry: ClassifyLogEntry): boolean {
    if (entry.seq < this.floor) return this.recordDiscarded(entry.seq);
    if (this.entries.has(entry.seq)) return false;
    this.entries.set(entry.seq, entry);
    if (entry.level !== "info") this.problems += 1;
    this.pending.set(entry.seq, entry);
    this.push(entry.seq);
    if (this.entries.size > this.limit) {
      const seq = this.pop();
      this.remove(seq);
      this.floor = seq + 1;
      this.recordDiscarded(seq);
    }
    return true;
  }

  merge(entries: ClassifyLogEntry[], dropped: number): void {
    if (dropped > this.remoteDropped) {
      // 后端从零连续编号，dropped 确认的是已淘汰前缀；回收已被权威计数覆盖的区间。
      const remaining: [number, number][] = [];
      for (const [start, end] of this.discardedRanges) {
        this.localDropped -= Math.max(0, Math.min(end, dropped - 1) - start + 1);
        if (end >= dropped) remaining.push([Math.max(start, dropped), end]);
      }
      this.discardedRanges = remaining;
      this.remoteDropped = dropped;
      if (dropped > this.highestDiscarded) this.droppedAtLeast = false;
    }
    if (dropped > this.floor) {
      this.floor = dropped;
      while (this.heap.length > 0 && this.heap[0]! < this.floor) {
        this.remove(this.pop());
      }
    }
    for (const entry of entries) this.add(entry);
  }

  missingRanges(first: number, next: number, limit = 8): [number, number][] | null {
    if (!Number.isSafeInteger(first) || !Number.isSafeInteger(next) || first < 0 || next < first || next - first > this.limit) return null;
    const gaps: [number, number][] = [];
    for (let seq = first; seq < next;) {
      if (this.entries.has(seq)) {
        seq++;
      } else {
        const start = seq++;
        while (seq < next && !this.entries.has(seq)) seq++;
        gaps.push([start, seq]);
        if (gaps.length > limit) return null;
      }
    }
    return gaps;
  }

  snapshot() {
    if (this.pending.size > 0 || this.oldestPublished !== this.floor) {
      const touched = new Map<number, ClassifyLogEntry[]>();
      const floor = this.floor;
      const firstPage = Math.floor(floor / PAGE_SIZE);
      if (floor !== this.oldestPublished) {
        for (const page of this.pages.keys()) {
          if (page < firstPage) this.pages.delete(page);
        }
        const partial = this.pages.get(firstPage)?.filter((entry) => entry.seq >= floor);
        if (partial?.length) touched.set(firstPage, partial);
        else this.pages.delete(firstPage);
      }
      for (const entry of this.pending.values()) {
        const page = Math.floor(entry.seq / PAGE_SIZE);
        let values = touched.get(page);
        if (!values) {
          values = [...(this.pages.get(page) ?? [])];
          touched.set(page, values);
        }
        values.push(entry);
      }
      for (const [page, values] of touched) this.pages.set(page, values.sort((a, b) => a.seq - b.seq));
      // 只冻结尾页的引用；日志面板未读取时不展开条目数组。
      const tailPages: ClassifyLogEntry[][] = [];
      let tailCount = 0;
      const ordered = [...this.pages.keys()].sort((a, b) => b - a);
      for (const page of ordered) {
        const values = this.pages.get(page)!;
        tailPages.push(values);
        tailCount += values.length;
        if (tailCount >= CLASSIFY_LOG_RENDER_LIMIT) break;
      }
      let latest: ClassifyLogEntry[] | undefined;
      this.view = {
        count: this.entries.size,
        latest: () => latest ??= latestEntries(tailPages),
      };
      this.oldestPublished = floor;
      this.pending.clear();
    }
    return {
      classifyLog: this.view,
      classifyLogProblems: this.problems,
      classifyLogDropped: this.localDropped + this.remoteDropped,
      classifyLogDroppedAtLeast: this.droppedAtLeast,
    };
  }

  private remove(seq: number): void {
    const entry = this.entries.get(seq);
    if (entry && entry.level !== "info") this.problems -= 1;
    this.entries.delete(seq);
    this.pending.delete(seq);
  }

  private recordDiscarded(seq: number): boolean {
    if (seq < this.remoteDropped) return false;
    this.highestDiscarded = Math.max(this.highestDiscarded, seq);
    const ranges = this.discardedRanges;
    let left = 0;
    let right = ranges.length;
    while (left < right) {
      const middle = (left + right) >> 1;
      if (ranges[middle]![1] < seq - 1) left = middle + 1;
      else right = middle;
    }
    const current = ranges[left];
    if (current && current[0] <= seq && current[1] >= seq) return false;
    if (current && current[1] === seq - 1) {
      current[1] = seq;
      const next = ranges[left + 1];
      if (next && next[0] === seq + 1) {
        current[1] = next[1];
        ranges.splice(left + 1, 1);
      }
    } else if (current && current[0] === seq + 1) {
      current[0] = seq;
    } else {
      if (ranges.length >= this.rangeLimit) {
        // 不猜缺口，也不忘掉去重依据；仅报告已知下界，等待后端快照校准。
        const changed = !this.droppedAtLeast;
        this.droppedAtLeast = true;
        return changed;
      }
      ranges.splice(left, 0, [seq, seq]);
    }
    this.localDropped += 1;
    return true;
  }

  private push(seq: number): void {
    const heap = this.heap;
    let i = heap.length;
    heap.push(seq);
    while (i > 0) {
      const parent = (i - 1) >> 1;
      if (heap[parent]! <= seq) break;
      heap[i] = heap[parent]!;
      i = parent;
    }
    heap[i] = seq;
  }

  private pop(): number {
    const heap = this.heap;
    const min = heap[0]!;
    const last = heap.pop()!;
    if (heap.length === 0) return min;
    let i = 0;
    while (i * 2 + 1 < heap.length) {
      let child = i * 2 + 1;
      if (child + 1 < heap.length && heap[child + 1]! < heap[child]!) child += 1;
      if (heap[child]! >= last) break;
      heap[i] = heap[child]!;
      i = child;
    }
    heap[i] = last;
    return min;
  }
}

function latestEntries(pages: readonly ClassifyLogEntry[][]): ClassifyLogEntry[] {
  const latest: ClassifyLogEntry[] = [];
  for (const values of pages) {
    for (let i = values.length - 1; i >= 0 && latest.length < CLASSIFY_LOG_RENDER_LIMIT; i -= 1) {
      latest.push(values[i]!);
    }
    if (latest.length === CLASSIFY_LOG_RENDER_LIMIT) break;
  }
  return latest;
}
