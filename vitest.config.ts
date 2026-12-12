/**
 * 前端单元测试配置。
 *
 * ⚠ 这个文件**刻意不改 `vite.config.ts`**。
 *
 * 文档 13.4 风险七写得很明确：引入前端测试属于基础设施变更，
 * 但「不要为了跑测试而改 `vite.config.ts` 的构建入口或产物结构」。
 * 所以测试有自己的一份配置，`npm run build` 完全不经过它——
 * 测试挂了也不会拦住打包，反之亦然。
 *
 * 依赖浏览器行为的测试保留 jsdom；纯计算和静态工件验证使用 Node。
 * 两组都按文件隔离，避免状态单例和模拟对象跨测试泄漏。
 */

import { configDefaults, defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";

const nodeTests = [
  "src/components/material-styles.test.ts",
  "src/lib/contract-assets.test.ts",
  "src/lib/cn.test.ts",
  "src/lib/drop-path.test.ts",
  "src/lib/flow.test.ts",
  "src/lib/font-assets.test.ts",
  "src/lib/frontend-structure.test.ts",
  "src/lib/java.test.ts",
  "src/lib/override-scope.test.ts",
  "src/lib/path-check.test.ts",
  "src/lib/paths.test.ts",
  "src/lib/scan-row-batch.test.ts",
  "src/lib/ui-scale.test.ts",
  "src/pages/mods-dir.test.ts",
];

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  test: {
    globals: true,
    projects: [
      { extends: true, test: { name: "纯逻辑", environment: "node", include: nodeTests } },
      {
        extends: true,
        test: {
          name: "浏览器环境",
          environment: "jsdom",
          include: ["src/**/*.test.{ts,tsx}"],
          exclude: [...configDefaults.exclude, ...nodeTests],
        },
      },
    ],
    // 测试与构建产物无关，不生成覆盖率报告时也保持安静
    reporters: ["default"],
    // 每个测试文件独立环境：store 是模块级单例，串着跑会互相污染
    isolate: true,
    restoreMocks: true,
    // 并发负载下给 DOM 交互留出余量，同时限制 worker，避免抢占导致随机超时。
    testTimeout: 20_000,
    hookTimeout: 20_000,
    maxWorkers: 2,
  },
});
