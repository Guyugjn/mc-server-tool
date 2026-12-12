/** 归集免安装 exe 到仓库根下的 release；不复制安装包，不触碰 data。 */
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  closeSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  lstatSync,
  openSync,
  readSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
} from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const defaultRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");

/** 目标必须留在仓库内；已有目录也不能经符号链接跳到仓库外。 */
export function assertReleaseDirectory(projectRoot, releaseDir) {
  const root = realpathSync(projectRoot);
  const expected = resolve(root, "release");
  if (resolve(releaseDir) !== expected) {
    throw new Error("归集目录必须是仓库根下的 release");
  }
  if (existsSync(releaseDir)) {
    const actual = realpathSync(releaseDir);
    const rel = relative(root, actual);
    if (!rel || rel === ".." || rel.startsWith(`..${sep}`) || isAbsolute(rel)) {
      throw new Error("归集目录经链接指向仓库外，已拒绝写入");
    }
    if (actual !== expected) {
      throw new Error("归集目录经链接指向其他目录，已拒绝写入");
    }
  }
}

function sha256Of(path, buffer) {
  const file = openSync(path, "r");
  try {
    const hash = createHash("sha256");
    for (;;) {
      const bytesRead = readSync(file, buffer, 0, buffer.length, null);
      if (bytesRead === 0) return hash.digest("hex");
      hash.update(buffer.subarray(0, bytesRead));
    }
  } finally {
    closeSync(file);
  }
}

export function readCargoReleaseMetadata(projectRoot) {
  const tauriRoot = join(projectRoot, "src-tauri");
  const result = spawnSync("cargo", ["metadata", "--no-deps", "--format-version", "1", "--locked"], {
    cwd: tauriRoot, encoding: "utf8",
  });
  if (result.error || result.status !== 0) {
    throw new Error(`读取 Cargo 发行元数据失败：${result.error?.message || result.stderr.trim() || result.signal}`);
  }
  const cargo = JSON.parse(result.stdout);
  const desktop = cargo.packages.find((pkg) => resolve(pkg.manifest_path) === join(tauriRoot, "Cargo.toml"));
  const core = cargo.packages.find((pkg) => resolve(pkg.manifest_path) === join(projectRoot, "crates", "triage-core", "Cargo.toml"));
  if (!desktop?.version || !core?.version || !isAbsolute(cargo.target_directory)) {
    throw new Error("Cargo 元数据缺少发行版本或目标目录");
  }
  if (desktop.version !== core.version) {
    throw new Error(`桌面包版本 ${desktop.version} 与关于页／更新检查使用的核心包版本 ${core.version} 不一致`);
  }
  return { version: desktop.version, targetDirectory: cargo.target_directory };
}

export function readReleaseConfig(projectRoot, cargoVersion) {
  const readJson = (...parts) => JSON.parse(readFileSync(join(projectRoot, ...parts), "utf8"));
  const { productName, version, mainBinaryName } = readJson("src-tauri", "tauri.conf.json");
  if (typeof productName !== "string" || !productName.trim()) {
    throw new Error("tauri.conf.json 必须包含非空 productName");
  }
  if (typeof mainBinaryName !== "string" || basename(mainBinaryName) !== mainBinaryName
    || /[\\/:*?"<>|]/.test(mainBinaryName) || mainBinaryName === "." || mainBinaryName === "..") {
    throw new Error("mainBinaryName 必须是有效文件名，不能包含目录");
  }
  const expectedBinary = `${productName}_v${cargoVersion}`;
  const lock = readJson("package-lock.json");
  const carriers = [
    ["tauri.conf.json 的 version", version, cargoVersion],
    ["tauri.conf.json 的 mainBinaryName", mainBinaryName, expectedBinary],
    ["package.json 的 version", readJson("package.json").version, cargoVersion],
    ["package-lock.json 的顶层 version", lock.version, cargoVersion],
    ["package-lock.json 的根包 version", lock.packages?.[""]?.version, cargoVersion],
  ];
  for (const [name, actual, expected] of carriers) {
    if (actual !== expected) throw new Error(`${name} 必须与 Cargo 版本一致：预期 ${expected}，实际 ${actual ?? "未设置"}`);
  }
  return { version: cargoVersion, mainBinaryName, portableName: `${mainBinaryName}.exe` };
}

/** 只归集调用方指定的工件；不按默认目录或同名文件猜测构建来源。 */
export function collectArtifacts({ projectRoot = defaultRoot, source, dryRun = false, log = console, cleanup = rmSync } = {}) {
  if (!source) throw new Error("必须用 --source 指定本次构建的免安装 exe");
  projectRoot = realpathSync(projectRoot);
  const releaseDir = resolve(projectRoot, "release");
  assertReleaseDirectory(projectRoot, releaseDir);
  const { version } = readCargoReleaseMetadata(projectRoot);
  const { portableName } = readReleaseConfig(projectRoot, version);
  const releasePortable = join(releaseDir, portableName);
  const requested = resolve(source);
  if (basename(requested) !== portableName) throw new Error(`构建产物文件名必须为 ${portableName}：${requested}`);
  const sourceInfo = lstatSync(requested, { throwIfNoEntry: false });
  if (!sourceInfo?.isFile()) throw new Error(`找不到指定的普通免安装 exe：${requested}`);
  const portablePath = realpathSync(requested);
  const sourceRelativeToRelease = relative(releaseDir, portablePath);
  if (!sourceRelativeToRelease || (!isAbsolute(sourceRelativeToRelease)
    && sourceRelativeToRelease !== ".." && !sourceRelativeToRelease.startsWith(`..${sep}`))) {
    throw new Error("release 下的文件不能作为构建来源");
  }

  log.log(`[归集] 仓库根：${projectRoot}`);
  log.log(`[归集] 交付目录：${releaseDir}`);
  log.log(`[归集] 目标文件：${releasePortable}`);
  // 已有目标也必须是普通文件；拒绝通过链接覆盖其他文件（包括 data）。
  const destinationInfo = lstatSync(releasePortable, { throwIfNoEntry: false });
  if (destinationInfo && (!destinationInfo.isFile() || destinationInfo.nlink > 1)) {
    throw new Error("目标 exe 不是独立普通文件，已拒绝覆盖");
  }
  const buffer = Buffer.allocUnsafe(256 * 1024);
  const srcHash = sha256Of(portablePath, buffer);
  const same = destinationInfo?.size === sourceInfo.size
    && sha256Of(releasePortable, buffer) === srcHash;
  let cleanupWarning;
  log.log(`[归集] 构建来源：${portablePath}`);
  log.log(`[归集] sha256：${srcHash}`);

  if (dryRun) {
    log.log(`[归集] 预演：${same ? "内容一致，将跳过复制" : "将归集免安装 exe"}；未创建目录或复制文件`);
  } else if (same) {
    log.log("[归集] 内容一致，跳过复制");
  } else {
    if (existsSync(releasePortable)
      && statSync(releasePortable).mtimeMs > statSync(portablePath).mtimeMs + 1000) {
      log.warn("[归集] 警告：已有交付文件更新，将按本次构建覆盖；不保留历史副本");
    }
    mkdirSync(releaseDir, { recursive: true });
    const stagingDir = mkdtempSync(join(releaseDir, ".归集-"));
    const stagedPortable = join(stagingDir, portableName);
    try {
      copyFileSync(portablePath, stagedPortable);
      if (sha256Of(stagedPortable, buffer) !== srcHash) {
        throw new Error("归集暂存文件的 sha256 与构建来源不一致");
      }
      const current = lstatSync(releasePortable, { throwIfNoEntry: false });
      if (current && (!current.isFile() || current.nlink > 1)) {
        throw new Error("目标 exe 不是独立普通文件，已拒绝覆盖");
      }
      renameSync(stagedPortable, releasePortable);
    } finally {
      try {
        cleanup(stagingDir, { recursive: true, force: true });
      } catch (error) {
        cleanupWarning = `无法清理归集暂存目录 ${stagingDir}：${error.message ?? error}`;
        log.warn(`[归集] ${cleanupWarning}`);
      }
    }
    log.log(`[归集] 已复制：${releasePortable}`);
  }
  log.log(`[归集] ${dryRun ? "预演完成" : "完成"}，交付目录为 ${releaseDir}`);
  return { projectRoot, releaseDir, portablePath, releasePortable, sha256: srcHash, copied: !dryRun && !same, cleanupWarning };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const args = process.argv.slice(2);
    let source;
    let dryRun = false;
    for (let i = 0; i < args.length; i++) {
      if (args[i] === "--dry-run" && !dryRun) dryRun = true;
      else if (args[i] === "--source" && !source && args[i + 1] && !args[i + 1].startsWith("--")) source = args[++i];
      else throw new Error("用法：npm run collect -- --source <本次构建的 exe> [--dry-run]");
    }
    collectArtifacts({ source, dryRun });
  } catch (error) {
    console.error(`[归集] 失败：${error.message}`);
    process.exitCode = 1;
  }
}
