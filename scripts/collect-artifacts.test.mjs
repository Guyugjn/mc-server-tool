import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { linkSync, mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { assertReleaseDirectory, collectArtifacts } from "./collect-artifacts.mjs";

const silent = { log() {}, warn() {} };

function fixture(t, { nestedTarget = false, release = false } = {}) {
  const root = mkdtempSync(join(tmpdir(), "归集回归-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, "src-tauri"));
  writeFileSync(join(root, "src-tauri", "tauri.conf.json"), JSON.stringify({
    productName: "测试工具", version: "0.1.0", mainBinaryName: "测试工具_v0.1.0",
  }));
  const target = nestedTarget ? join(root, "src-tauri", "target", "release") : join(root, "target", "release");
  mkdirSync(target, { recursive: true });
  const source = join(target, "测试工具_v0.1.0.exe");
  writeFileSync(source, "新构建");
  if (release) mkdirSync(join(root, "release"));
  return { root, source, target, destination: join(root, "release", "测试工具_v0.1.0.exe") };
}

test("归集到仓库内而非父级 release，并保留同目录 data", (t) => {
  const { root, destination } = fixture(t, { release: true });
  const data = join(root, "release", "data", "config.json");
  mkdirSync(dirname(data));
  writeFileSync(data, "用户原始数据");
  const result = collectArtifacts({ projectRoot: root, log: silent });
  assert.equal(result.releaseDir, resolve(root, "release"));
  assert.equal(result.copied, true);
  assert.equal(readFileSync(destination, "utf8"), "新构建");
  assert.equal(readFileSync(data, "utf8"), "用户原始数据");
});

test("预演输出解析路径且不创建 release", (t) => {
  const { root, destination } = fixture(t);
  const logs = [];
  const result = collectArtifacts({ projectRoot: root, dryRun: true, log: { log: (s) => logs.push(s), warn() {} } });
  assert.equal(result.copied, false);
  assert.throws(() => readFileSync(destination), { code: "ENOENT" });
  assert.throws(() => readFileSync(join(root, "release")), { code: "ENOENT" });
  assert.ok(logs.some((s) => s.includes(resolve(root, "release"))));
  assert.ok(logs.some((s) => s.includes("预演完成")));
});

test("预演不覆盖已有交付物及 data", (t) => {
  const { root, destination } = fixture(t, { release: true });
  writeFileSync(destination, "原始发行");
  collectArtifacts({ projectRoot: root, dryRun: true, log: silent });
  assert.equal(readFileSync(destination, "utf8"), "原始发行");
});

test("目录自检拒绝仓库外与其他子目录", (t) => {
  const { root } = fixture(t);
  assert.throws(() => assertReleaseDirectory(root, resolve(root, "..", "release")), /仓库根下/);
  assert.throws(() => assertReleaseDirectory(root, resolve(root, "release", "data")), /仓库根下/);
});

test("目录自检拒绝链接到仓库外的 release", (t) => {
  const { root } = fixture(t);
  const outside = mkdtempSync(join(tmpdir(), "归集外部-"));
  t.after(() => rmSync(outside, { recursive: true, force: true }));
  symlinkSync(outside, join(root, "release"), "junction");
  assert.throws(() => collectArtifacts({ projectRoot: root, dryRun: true, log: silent }), /仓库外/);
});

test("目录自检拒绝链接到仓库内其他数据目录", (t) => {
  const { root } = fixture(t);
  const data = join(root, "data");
  mkdirSync(data);
  symlinkSync(data, join(root, "release"), "junction");
  assert.throws(() => collectArtifacts({ projectRoot: root, dryRun: true, log: silent }), /其他目录/);
});

test("主 target 目录存在但无 exe 时仍查找 src-tauri 产物", (t) => {
  const { root, source } = fixture(t, { nestedTarget: true });
  mkdirSync(join(root, "target", "release"), { recursive: true });
  assert.equal(collectArtifacts({ projectRoot: root, dryRun: true, log: silent }).portablePath, source);
});

test("拒绝以其他文件的硬链接作为交付目标", (t) => {
  const { root, destination } = fixture(t, { release: true });
  const data = join(root, "release", "config.json");
  writeFileSync(data, "用户数据");
  linkSync(data, destination);
  assert.throws(() => collectArtifacts({ projectRoot: root, log: silent }), /独立普通文件/);
  assert.equal(readFileSync(data, "utf8"), "用户数据");
});

test("校验通过后替换旧交付文件并保留数据", (t) => {
  const { root, destination } = fixture(t, { release: true });
  const data = join(root, "release", "data", "config.json");
  mkdirSync(dirname(data));
  writeFileSync(data, "用户数据");
  writeFileSync(destination, "原始发行");
  assert.equal(collectArtifacts({ projectRoot: root, log: silent }).copied, true);
  assert.equal(readFileSync(destination, "utf8"), "新构建");
  assert.equal(readFileSync(data, "utf8"), "用户数据");
  assert.deepEqual(readdirSync(join(root, "release")).sort(), ["data", "测试工具_v0.1.0.exe"].sort());
});

test("暂存文件校验失败时保留旧交付文件", (t) => {
  const { root, source, destination } = fixture(t, { release: true });
  writeFileSync(destination, "原始发行");
  const log = {
    log(message) {
      if (message.startsWith("[归集] sha256：")) writeFileSync(source, "复制前被改变");
    },
    warn() {},
  };
  assert.throws(() => collectArtifacts({ projectRoot: root, log }), /sha256/);
  assert.equal(readFileSync(destination, "utf8"), "原始发行");
  assert.deepEqual(readdirSync(join(root, "release")), ["测试工具_v0.1.0.exe"]);
});

test("相同内容跳过复制且返回一致哈希", (t) => {
  const { root } = fixture(t);
  const first = collectArtifacts({ projectRoot: root, log: silent });
  const second = collectArtifacts({ projectRoot: root, log: silent });
  assert.equal(second.copied, false);
  assert.equal(first.sha256, second.sha256);
});

test("跨多个缓冲区的尾部差异会替换且完整摘要与标准值相同", (t) => {
  const { root, source, destination } = fixture(t, { release: true });
  const bytes = Buffer.alloc(2 * 256 * 1024 + 3, 17);
  writeFileSync(destination, bytes);
  bytes[bytes.length - 1] = 83;
  writeFileSync(source, bytes);
  const actual = collectArtifacts({ projectRoot: root, log: silent });
  assert.equal(actual.copied, true);
  assert.equal(actual.sha256, createHash("sha256").update(bytes).digest("hex"));
  assert.deepEqual(readFileSync(destination), bytes);
  assert.equal(collectArtifacts({ projectRoot: root, log: silent }).copied, false);
});

test("拒绝含目录的产物名且不写 release", (t) => {
  const { root } = fixture(t);
  writeFileSync(join(root, "src-tauri", "tauri.conf.json"), JSON.stringify({
    productName: "测试工具", version: "0.1.0", mainBinaryName: "../data/config",
  }));
  assert.throws(() => collectArtifacts({ projectRoot: root, log: silent }), /不能包含目录/);
});

test("缺失产物明确失败而非报告归集成功", (t) => {
  const { root, source } = fixture(t);
  rmSync(source);
  assert.throws(() => collectArtifacts({ projectRoot: root, dryRun: true, log: silent }), /找不到免安装/);
});
