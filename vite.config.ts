import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import path from "node:path";

// Tauri 在开发时通过固定端口访问前端，端口被占用就直接失败而不是静默换端口
export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    // 用 import.meta.dirname 而不是 __dirname：后者在 Vite 未来版本
    // 的 native config loader 下不可用
    alias: { "@": path.resolve(import.meta.dirname, "src") },
  },
  clearScreen: false,
  server: {
    port: 5273,
    strictPort: true,
    watch: {
      // ⚠ `target/` 必须排除，而且它就在**项目根**（Cargo workspace 根在本目录），
      // 不是 `src-tauri/target`。原先只忽略了 src-tauri 与 crates，于是 Vite
      // 一直在监听 `target/debug/deps/*.exe|*.pdb`：
      //   1. 每次 cargo 构建都触发一次无意义的页面重载；
      //   2. 构建中途这些文件被占用，watcher 刷 `EBUSY: resource busy or locked`；
      //   3. 项目根还有一个 `dist/`（Vite 自己的产物）与 `.tmp-test/`，
      //      它们同样不该触发重载。
      //
      // 用 `**/target/**` 而不是 `target/**`：既覆盖根目录那份，也覆盖
      // 将来可能出现的嵌套 target（例如某个 crate 单独构建）。
      ignored: [
        "**/src-tauri/**",
        "**/crates/**",
        "**/target/**",
        "**/dist/**",
        "**/.tmp-test/**",
        "**/.snapshots/**",
      ],
    },
  },
  build: {
    target: "chrome110",
    sourcemap: false,
    outDir: "dist",
    emptyOutDir: true,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            { name: "vendor-react", test: /node_modules[\\/](react|react-dom|scheduler)(?:[\\/]|$)/, priority: 30 },
            { name: "vendor-motion", test: /node_modules[\\/](motion|motion-dom|motion-utils|framer-motion)(?:[\\/]|$)/, priority: 20 },
            { name: "vendor-ui", test: /node_modules[\\/](radix-ui|@radix-ui|@floating-ui)[\\/]/, priority: 10 },
          ],
        },
      },
    },
  },
});
