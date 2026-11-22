/** 归集免安装 exe 到仓库根下的 release；不复制安装包，不触碰 data。 */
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
  readdirSync,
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

/** 可注入隔离仓库用于测试；命令行始终按脚本所在仓库定位。 */
export function collectArtifacts({ projectRoot = defaultRoot, dryRun = false, log = console } = {}) {
  projectRoot = realpathSync(projectRoot);
  const releaseDir = resolve(projectRoot, "release");
  assertReleaseDirectory(projectRoot, releaseDir);
  const conf = JSON.parse(readFileSync(join(projectRoot, "src-tauri", "tauri.conf.json"), "utf8"));
  const { productName, version, mainBinaryName } = conf;
  if (!productName || !version || !mainBinaryName) {
    throw new Error("tauri.conf.json 必须包含 productName、version 与 mainBinaryName");
  }
  if (typeof mainBinaryName !== "string" || basename(mainBinaryName) !== mainBinaryName
    || /[\\/]/.test(mainBinaryName) || mainBinaryName === "." || mainBinaryName === "..") {
    throw new Error("mainBinaryName 必须是文件名，不能包含目录");
  }
  const portableName = `${mainBinaryName}.exe`;
  const releasePortable = join(releaseDir, portableName);
  const targetDir = [
    join(projectRoot, "target", "release"),
    join(projectRoot, "src-tauri", "target", "release"),
  ].find((dir) => existsSync(join(dir, portableName)));

  log.log(`[归集] 仓库根：${projectRoot}`);
  log.log(`[归集] 交付目录：${releaseDir}`);
  log.log(`[归集] 目标文件：${releasePortable}`);
  if (!targetDir) {
    throw new Error(`找不到免安装 exe ${portableName}（已检查两处 target/release），请先构建`);
  }
  const portablePath = join(targetDir, portableName);
  const sourceInfo = statSync(portablePath);
  if (!sourceInfo.isFile()) {
    throw new Error(`免安装产物不是文件：${portablePath}`);
  }
  // 已有目标也必须是普通文件；拒绝通过链接覆盖其他文件（包括 data）。
  const destinationInfo = lstatSync(releasePortable, { throwIfNoEntry: false });
  if (destinationInfo && (!destinationInfo.isFile() || destinationInfo.nlink > 1)) {
    throw new Error("目标 exe 不是独立普通文件，已拒绝覆盖");
  }
  const buffer = Buffer.allocUnsafe(256 * 1024);
  const srcHash = sha256Of(portablePath, buffer);
  const same = destinationInfo?.size === sourceInfo.size
    && sha256Of(releasePortable, buffer) === srcHash;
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
      rmSync(stagingDir, { recursive: true, force: true });
    }
    log.log(`[归集] 已复制：${releasePortable}`);
  }
  const nsisDir = join(targetDir, "bundle", "nsis");
  if (existsSync(nsisDir)) {
    const setups = readdirSync(nsisDir).filter((name) => /setup.*\.exe$/i.test(name));
    if (setups.length) {
      log.log(`[归集] 发现已有安装包（未复制，是否本次构建需另行核对）：${join(nsisDir, setups[0])}`);
    }
  }
  log.log(`[归集] ${dryRun ? "预演完成" : "完成"}，交付目录为 ${releaseDir}`);
  return { projectRoot, releaseDir, portablePath, releasePortable, sha256: srcHash, copied: !dryRun && !same };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const args = process.argv.slice(2);
    if (args.some((arg) => arg !== "--dry-run")) {
      throw new Error("只支持 --dry-run 参数");
    }
    collectArtifacts({ dryRun: args.includes("--dry-run") });
  } catch (error) {
    console.error(`[归集] 失败：${error.message}`);
    process.exitCode = 1;
  }
}