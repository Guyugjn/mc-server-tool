/**
 * 打包产物归集。
 *
 * `npm run app:build` 跑完之后自动执行：把免安装 exe 复制一份到
 * 项目根的 `release/`，供直接分发。
 *
 * ── 为什么只归集免安装 exe（2026-11-03 改） ──
 *
 * 用户拍板「只要免安装 exe」。安装包（NSIS）不再复制进 `release/`，
 * 理由不是省空间，而是**减少歧义**：两个文件同名同版本号、只差一个
 * 「_安装包」后缀，发给人时很容易发错，而两者的行为完全不同
 * （一个双击即用，一个要装到用户目录）。
 *
 * ⚠ NSIS 仍然会构建（`tauri.conf.json` 的 `bundle.targets` 没改）——
 * 留着是因为 `tauri build` 顺手就产出了，删掉它反而要改配置、
 * 还可能让 `tauri build` 的产物路径分支变复杂。只是**不往 release 复制**。
 *
 * ── 为什么还需要这个脚本 ──
 *
 * Tauri 的免安装 exe 名字由 `mainBinaryName` 决定，落在 `target/release/`。
 * 那个路径随 workspace 结构变化（可能在项目根，也可能在 src-tauri 下），
 * 而且用户不该去 target 里翻产物。归集一步把「在哪」和「叫什么」都定死。
 *
 * **版本号只信一处**：从 tauri.conf.json 读，脚本里不再写第二遍。
 * 否则改版本时一定会漏掉一个。
 */

import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  statSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const projectRoot = resolve(here, "..");
const releaseDir = resolve(projectRoot, "..", "release");

const conf = JSON.parse(
  readFileSync(join(projectRoot, "src-tauri", "tauri.conf.json"), "utf8"),
);

const productName = conf.productName;
const version = conf.version;
// 免安装 exe 的名字由 mainBinaryName 决定，**必须从配置读**。
// 曾经这里自己拼 `${productName}_v${version}.exe`，等于把同一条规则
// 在两个地方各写一遍：只改 mainBinaryName 时脚本会找不到产物，
// 而它的报错还在提示「检查 mainBinaryName 是否为（脚本自己拼的值）」——
// 拿一个假前提去校验另一个假前提。
const mainBinaryName = conf.mainBinaryName;

if (!productName || !version) {
  console.error("[归集] tauri.conf.json 里缺少 productName 或 version");
  process.exit(1);
}

if (!mainBinaryName) {
  console.error(
    "[归集] tauri.conf.json 里缺少 mainBinaryName。\n" +
      "免安装 exe 的文件名由它决定，缺了就无法定位产物。",
  );
  process.exit(1);
}

// 免安装 exe 的最终名字
const portableName = `${mainBinaryName}.exe`;

// Cargo 的 target 目录跟着 workspace 走，可能在项目根，也可能在 src-tauri 下。
// 两个都试一下，别把路径写死——写死了换个 workspace 结构就失效。
const targetDir = [
  join(projectRoot, "target", "release"),
  join(projectRoot, "src-tauri", "target", "release"),
].find((p) => existsSync(p));

if (!targetDir) {
  console.error(
    "[归集] 找不到 target/release（试过项目根与 src-tauri 下两处）。\n" +
      "先跑 npm run app:build 生成产物。",
  );
  process.exit(1);
}

const portablePath = join(targetDir, portableName);

/* ── 1. 免安装 exe 必须在 ── */

if (!existsSync(portablePath)) {
  console.error(
    `[归集] 找不到免安装 exe：${portablePath}\n` +
      `检查 tauri.conf.json 的 mainBinaryName（当前为「${mainBinaryName}」）` +
      `与 version（当前为「${version}」）是否与实际构建一致。`,
  );
  process.exit(1);
}

/* ── 2. 新鲜度检查 ── */

// ⚠⚠ 这一整段守的是「发出去的到底是不是这一次构建的东西」。 ⚠⚠
//
// 历史事故（2026-11-03）：我在复制之前先跑了归集、把 `release/` 里的
// 旧版覆盖掉了，然后才去算哈希对比「两处是否相同」——当然相同，
// 因为比的是我自己刚复制出来的副本。于是判定「重复、可删」，
// 把当时唯一的那份旧版删了。**先覆盖再验算，等于把结论倒推成证据。**
//
// 现在的规矩：
//   1. 覆盖前先比 mtime，目标更新时**明确告知**（说明这次覆盖掉的是什么）；
//   2. 用内容哈希决定「要不要复制」——相同就跳过，省一次 IO，
//      也让日志能说清「这次构建的产物与上次是否一致」。
//
// ── 为什么不再生成 `.bak-<时间戳>`（2026-11-07 用户要求） ──
//
// 用户明确要求「release 只放最新一版，不要历史版本」。旧规矩的备份逻辑
// 让 release 里堆了 10 个 .bak 文件、合计 85 MB，全部是历次构建的中间产物。
// 它们挡住的是「覆盖掉唯一一份找不回来的产物」这个风险，而本项目每个
// 产物都来自本仓库某次构建——**要不要留历史版本，是用户的选择，
// 不是脚本替用户决定的**。所以现在：同一文件名只保留最新一份。
//
// ⚠ 需要回溯某个旧版时，没有备份可用。这是明知的代价。
const releasePortable = join(releaseDir, portableName);

/** 算文件的 sha256，用来判断「两份是不是同一份内容」。 */
function sha256Of(path) {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

if (existsSync(releasePortable)) {
  const srcMtime = statSync(portablePath).mtimeMs;
  const dstMtime = statSync(releasePortable).mtimeMs;
  const fmt = (ms) => new Date(ms).toLocaleString("zh-CN");

  if (dstMtime > srcMtime + 1000) {
    console.warn(
      `[归集] 警告：release 里已有的那份比这次构建的更新。\n` +
        `  已存在：${fmt(dstMtime)}\n` +
        `  本次构建：${fmt(srcMtime)}\n` +
        `  release 只保留最新一版，这份会被本次构建覆盖（不做备份）。`,
    );
  }

  const srcHash = sha256Of(portablePath);
  const dstHash = sha256Of(releasePortable);
  if (srcHash === dstHash) {
    console.log(
      `[归集] release 里那份与本次构建内容一致（sha256 ${srcHash.slice(0, 12)}…），跳过复制`,
    );
    finish();
  }

  console.log(`[归集] 覆盖 release 里的旧产物（按用户要求只保留最新一版）`);
}

/* ── 3. 复制到 release/ ── */

mkdirSync(releaseDir, { recursive: true });
copyFileSync(portablePath, releasePortable);
console.log(`[归集] 已复制：release/${portableName}`);
console.log(`[归集] sha256：${sha256Of(releasePortable)}`);

finish();

/** 收尾：只产出免安装 exe，安装包不复制但把位置说清楚。 */
function finish() {
  // 安装包不复制（用户拍板），但把它的位置说清楚，
  // 免得下次有人以为「打包没产出安装包」。
  const nsisDir = join(targetDir, "bundle", "nsis");
  if (existsSync(nsisDir)) {
    const setups = readdirSync(nsisDir).filter((f) => {
      const lower = f.toLowerCase();
      return lower.endsWith(".exe") && lower.includes("setup");
    });
    if (setups.length > 0) {
      console.log(
        `[归集] 安装包已构建但**未复制**（按用户要求只发免安装 exe）：\n` +
          `  ${join(nsisDir, setups[0])}`,
      );
    }
  }

  console.log(`\n[归集] 完成，产物在 ${releaseDir}`);
  process.exit(0);
}
