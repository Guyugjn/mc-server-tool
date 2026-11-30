import { spawnSync } from "node:child_process";
import { lstatSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { collectArtifacts, readCargoReleaseMetadata, readReleaseConfig } from "./collect-artifacts.mjs";

const target = "x86_64-pc-windows-msvc";

try {
  const [mode, ...extra] = process.argv.slice(2);
  if (extra.length || ![undefined, "--check-only", "--build-only"].includes(mode)) {
    throw new Error("用法：npm run app:build -- [--check-only | --build-only]");
  }
  const projectRoot = realpathSync(fileURLToPath(new URL("..", import.meta.url)));
  const { version, targetDirectory } = readCargoReleaseMetadata(projectRoot);
  const { mainBinaryName, portableName } = readReleaseConfig(projectRoot, version);
  console.log(`[发行] Cargo 版本及承载值一致：${version}`);
  if (mode !== "--check-only") {
    if (process.platform !== "win32") throw new Error("本项目只构建 Windows x64 发行版");
    const source = join(targetDirectory, target, "release", portableName);
    const cli = join(projectRoot, "node_modules", "@tauri-apps", "cli", "tauri.js");
    const config = JSON.stringify({ version, mainBinaryName });
    const build = spawnSync(process.execPath, [cli, "build", "--ci", "--target", target, "--config", config, "--", "--locked"], {
      cwd: projectRoot,
      env: { ...process.env, CARGO_TARGET_DIR: targetDirectory },
      stdio: "inherit",
    });
    if (build.error || build.status !== 0) {
      throw new Error(`Tauri 发行构建失败：${build.error?.message || build.signal || `退出码 ${build.status}`}`);
    }
    if (!lstatSync(source, { throwIfNoEntry: false })?.isFile()) {
      throw new Error(`本次构建未生成指定免安装 exe：${source}`);
    }
    if (mode === "--build-only") console.log(`[发行] 构建完成，未归集：${source}`);
    else collectArtifacts({ projectRoot, source });
  }
} catch (error) {
  console.error(`[发行] 失败：${error.message}`);
  process.exitCode = 1;
}
