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
 * 用 jsdom 而不是 happy-dom：本项目大量依赖 `classList`、
 * `document.documentElement.style.setProperty` 这些 DOM 细节
 * （主题、密度、风格、背景图全都靠改根元素），jsdom 的保真度更高。
 */

import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  test: {
    environment: "jsdom",
    globals: true,
    include: ["src/**/*.test.{ts,tsx}"],
    // 测试与构建产物无关，不生成覆盖率报告时也保持安静
    reporters: ["default"],
    // 每个测试文件独立环境：store 是模块级单例，串着跑会互相污染
    isolate: true,
    restoreMocks: true,
    // 并发负载下给 DOM 交互留出余量，同时限制 worker，避免抢占导致随机超时。
    testTimeout: 20_000,
    hookTimeout: 20_000,
    minWorkers: 1,
    maxWorkers: 2,
  },
});
