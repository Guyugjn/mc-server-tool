/** 可复现的 Node.js 合批算法测量；不代表 WebView2、IPC、React 或原生帧率。 */
import { readFileSync } from "node:fs";
import { performance } from "node:perf_hooks";
import ts from "typescript";

const source = readFileSync(new URL("../src/lib/scan-row-batch.ts", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ES2022 } }).outputText;
const { createScanRowBatch, SCAN_ROW_BATCH_LIMIT, SCAN_ROW_BATCH_MS } = await import(`data:text/javascript;base64,${Buffer.from(compiled).toString("base64")}`);

function measure(count, batched) {
  let live = [];
  let copies = 0;
  let slots = 0;
  const profiles = Array.from({ length: count }, (_, index) => ({ id: `模组-${index}` }));
  const start = performance.now();
  const batch = batched ? createScanRowBatch((rows) => {
    slots += live.length;
    copies++;
    const next = live.slice();
    for (const [index, profile] of rows) next[index] = profile;
    live = next;
  }) : null;
  // 元数据、远程结论、复筛各一次；每轮末尾显式 flush，覆盖不足一批的尾部。
  for (let pass = 0; pass < 3; pass++) {
    for (let index = 0; index < count; index++) {
      if (batch) batch.pushBatch([[index, profiles[index]]]);
      else {
        slots += live.length;
        copies++;
        const next = live.slice();
        next[index] = profiles[index];
        live = next;
      }
    }
    batch?.flush();
  }
  batch?.dispose();
  const elapsed = performance.now() - start;
  if (live.length !== count || profiles.some((profile, index) => live[index] !== profile)) throw new Error("测量结果不完整");
  return { 毫秒: Number(elapsed.toFixed(3)), 发布次数: copies, 复制数组槽位: slots };
}

const median = (values) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)];
const results = [];
for (const count of [300, 1500, 10000]) {
  measure(count, false); measure(count, true);
  const before = [], after = [];
  for (let run = 0; run < 7; run++) {
    before.push(measure(count, false));
    after.push(measure(count, true));
  }
  results.push({ 行数: count, 事件数: count * 3,
    原逐事件: { ...before[0], 毫秒: median(before.map((item) => item.毫秒)) },
    有界批量: { ...after[0], 毫秒: median(after.map((item) => item.毫秒)) } });
}
console.log(JSON.stringify({ 环境: { Node: process.version, 平台: process.platform, 架构: process.arch },
  测量边界: "真实helper、合成突发事件、7轮中位数；仅Node算法时间，不含IPC、DOM、React、WebView2或原生性能",
  批量上限: SCAN_ROW_BATCH_LIMIT, 定时窗口毫秒: SCAN_ROW_BATCH_MS, 结果: results }, null, 2));
