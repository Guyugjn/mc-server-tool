import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { linkSync, mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { assertReleaseDirectory, collectArtifacts, readCargoReleaseMetadata, readReleaseConfig } from "./collect-artifacts.mjs";

const silent = { log() {}, warn() {} };
const portableName = "测试工具_v0.1.0.exe";
const config = { productName: "测试工具", version: "0.1.0", mainBinaryName: "测试工具_v0.1.0" };

function fixture(t, { release = false } = {}) {
  const root = mkdtempSync(join(tmpdir(), "归集回归-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const write = (path, content) => {
    const target = join(root, path);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, typeof content === "string" ? content : JSON.stringify(content));
  };
  write("Cargo.toml", '[workspace]\nresolver = "2"\nmembers = ["src-tauri", "crates/triage-core"]\n[workspace.package]\nversion = "0.1.0"\n');
  write("src-tauri/Cargo.toml", '[package]\nname = "modtriage"\nversion.workspace = true\n');
  write("src-tauri/src/main.rs", "fn main() {}\n");
  write("crates/triage-core/Cargo.toml", '[package]\nname = "triage-core"\nversion.workspace = true\n');
  write("crates/triage-core/src/lib.rs", "");
  write("Cargo.lock", 'version = 4\n[[package]]\nname = "modtriage"\nversion = "0.1.0"\n[[package]]\nname = "triage-core"\nversion = "0.1.0"\n');
  write("src-tauri/tauri.conf.json", config);
  write("package.json", { version: "0.1.0" });
  write("package-lock.json", { version: "0.1.0", packages: { "": { version: "0.1.0" } } });
  const source = join(root, "含空格 的目标", "release", portableName);
  write(join("含空格 的目标", "release", portableName), "新构建");
  if (release) mkdirSync(join(root, "release"));
  const collect = (opts) => collectArtifacts({ projectRoot: root, source, log: silent, ...opts });
  return { root, source, destination: join(root, "release", portableName), collect, write };
}

function leaveStaleExecutables(write) {
  write(join("target", "release", portableName), "旧默认构建");
  write(join("src-tauri", "target", "release", portableName), "旧桌面构建");
}

test("归集到仓库内而非父级 release，并保留同目录 data", (t) => {
  const { root, destination, collect, write } = fixture(t, { release: true });
  write("release/data/config.json", "用户原始数据");
  const result = collect();
  assert.equal(result.releaseDir, resolve(root, "release"));
  assert.equal(result.copied, true);
  assert.equal(readFileSync(destination, "utf8"), "新构建");
  assert.equal(readFileSync(join(root, "release/data/config.json"), "utf8"), "用户原始数据");
});

test("预演输出解析路径且不创建 release", (t) => {
  const { root, destination, collect } = fixture(t);
  const logs = [];
  const result = collect({ dryRun: true, log: { log: (s) => logs.push(s), warn() {} } });
  assert.equal(result.copied, false);
  assert.throws(() => readFileSync(destination), { code: "ENOENT" });
  assert.throws(() => readFileSync(join(root, "release")), { code: "ENOENT" });
  assert.ok(logs.some((s) => s.includes(resolve(root, "release"))));
  assert.ok(logs.some((s) => s.includes("预演完成")));
});

test("预演不覆盖已有交付物", (t) => {
  const { destination, collect } = fixture(t, { release: true });
  writeFileSync(destination, "原始发行");
  collect({ dryRun: true });
  assert.equal(readFileSync(destination, "utf8"), "原始发行");
});

test("目录自检拒绝仓库外与其他子目录", (t) => {
  const { root } = fixture(t);
  assert.throws(() => assertReleaseDirectory(root, resolve(root, "..", "release")), /仓库根下/);
  assert.throws(() => assertReleaseDirectory(root, resolve(root, "release", "data")), /仓库根下/);
});

test("目录自检拒绝链接到仓库外的 release", (t) => {
  const { root, collect } = fixture(t);
  const outside = mkdtempSync(join(tmpdir(), "归集外部-"));
  t.after(() => rmSync(outside, { recursive: true, force: true }));
  symlinkSync(outside, join(root, "release"), "junction");
  assert.throws(() => collect({ dryRun: true }), /仓库外/);
});

test("目录自检拒绝链接到仓库内其他数据目录", (t) => {
  const { root, collect } = fixture(t);
  const data = join(root, "data");
  mkdirSync(data);
  symlinkSync(data, join(root, "release"), "junction");
  assert.throws(() => collect({ dryRun: true }), /其他目录/);
});

test("显式自定义产物胜过两个默认位置的旧文件", (t) => {
  const { root, source, destination, collect, write } = fixture(t);
  leaveStaleExecutables(write);
  const result = collect();
  assert.equal(result.portablePath, source);
  assert.equal(readFileSync(destination, "utf8"), "新构建");
  assert.equal(readFileSync(join(root, "target", "release", portableName), "utf8"), "旧默认构建");
});

test("未指定来源或自定义来源缺失时，不回落任何旧产物、不创建 release", (t) => {
  const { root, source, collect, write } = fixture(t);
  leaveStaleExecutables(write);
  rmSync(source);
  assert.throws(() => collect({ source: undefined }), /--source/);
  assert.throws(() => collect(), /找不到指定的普通免安装 exe/);
  assert.throws(() => readdirSync(join(root, "release")), { code: "ENOENT" });
});

test("拒绝以其他文件的硬链接作为交付目标", (t) => {
  const { root, destination, collect } = fixture(t, { release: true });
  const data = join(root, "release", "config.json");
  writeFileSync(data, "用户数据");
  linkSync(data, destination);
  assert.throws(() => collect(), /独立普通文件/);
  assert.equal(readFileSync(data, "utf8"), "用户数据");
});

test("拒绝以既有发行文件为构建来源", (t) => {
  const { destination, collect } = fixture(t, { release: true });
  writeFileSync(destination, "原始发行");
  assert.throws(() => collect({ source: destination }), /release 下的文件/);
});

test("校验通过后替换旧交付文件并保留数据", (t) => {
  const { root, destination, collect, write } = fixture(t, { release: true });
  write("release/data/config.json", "用户数据");
  writeFileSync(destination, "原始发行");
  assert.equal(collect().copied, true);
  assert.equal(readFileSync(destination, "utf8"), "新构建");
  assert.equal(readFileSync(join(root, "release/data/config.json"), "utf8"), "用户数据");
  assert.deepEqual(readdirSync(join(root, "release")).sort(), ["data", portableName].sort());
});

test("暂存文件校验失败时保留旧交付文件", (t) => {
  const { root, source, destination, collect } = fixture(t, { release: true });
  writeFileSync(destination, "原始发行");
  const log = {
    log(message) {
      if (message.startsWith("[归集] sha256：")) writeFileSync(source, "复制前被改变");
    },
    warn() {},
  };
  assert.throws(() => collect({ log }), /sha256/);
  assert.equal(readFileSync(destination, "utf8"), "原始发行");
  assert.deepEqual(readdirSync(join(root, "release")), [portableName]);
});

test("替换成功后清理失败只警告，保留已归集回执", (t) => {
  const { destination, collect } = fixture(t, { release: true });
  writeFileSync(destination, "原始发行");
  const warnings = [];
  const receipt = collect({
    cleanup() { throw new Error("模拟目录占用"); },
    log: { log() {}, warn(message) { warnings.push(message); } },
  });
  assert.equal(receipt.copied, true);
  assert.match(receipt.cleanupWarning, /模拟目录占用/);
  assert.equal(warnings.length, 1);
  assert.equal(readFileSync(destination, "utf8"), "新构建");
});

test("摘要校验与清理都失败时保留原错误和旧交付文件", (t) => {
  const { source, destination, collect } = fixture(t, { release: true });
  writeFileSync(destination, "原始发行");
  const warnings = [];
  assert.throws(() => collect({
    cleanup() { throw new Error("模拟目录占用"); },
    log: {
      log(message) {
        if (message.startsWith("[归集] sha256：")) writeFileSync(source, "复制前被改变");
      },
      warn(message) { warnings.push(message); },
    },
  }), /sha256/);
  assert.match(warnings[0], /模拟目录占用/);
  assert.equal(readFileSync(destination, "utf8"), "原始发行");
});

test("相同内容跳过复制且返回一致哈希", (t) => {
  const { collect } = fixture(t);
  const first = collect();
  const second = collect();
  assert.equal(second.copied, false);
  assert.equal(first.sha256, second.sha256);
});

test("跨多个缓冲区的尾部差异会替换且完整摘要与标准值相同", (t) => {
  const { source, destination, collect } = fixture(t, { release: true });
  const bytes = Buffer.alloc(2 * 256 * 1024 + 3, 17);
  writeFileSync(destination, bytes);
  bytes[bytes.length - 1] = 83;
  writeFileSync(source, bytes);
  const actual = collect();
  assert.equal(actual.copied, true);
  assert.equal(actual.sha256, createHash("sha256").update(bytes).digest("hex"));
  assert.deepEqual(readFileSync(destination), bytes);
  assert.equal(collect().copied, false);
});

test("拒绝含目录的产物名", (t) => {
  const { collect, write } = fixture(t);
  write("src-tauri/tauri.conf.json", { ...config, mainBinaryName: "../data/config" });
  assert.throws(() => collect(), /不能包含目录/);
});

test("Cargo 解析工作区继承的版本及自定义目标目录", (t) => {
  const { root, write } = fixture(t);
  write(".cargo/config.toml", '[build]\ntarget-dir = "输出 工件"\n');
  const { version, targetDirectory } = readCargoReleaseMetadata(root);
  assert.equal(version, "0.1.0");
  if (!process.env.CARGO_TARGET_DIR && !process.env.CARGO_BUILD_TARGET_DIR) {
    assert.equal(targetDirectory, join(root, "输出 工件"));
  }
  assert.equal(readReleaseConfig(root, version).portableName, portableName);
});

test("拒绝桌面版本与关于页、更新比较所用核心包版本分叉", (t) => {
  const { root, write } = fixture(t);
  write("crates/triage-core/Cargo.toml", '[package]\nname = "triage-core"\nversion = "0.2.0"\n');
  assert.throws(() => readCargoReleaseMetadata(root), /核心包版本 0\.2\.0 不一致/);
});

for (const [path, content, label] of [
  ["src-tauri/tauri.conf.json", { ...config, version: "0.2.0" }, "tauri.conf.json 的 version"],
  ["src-tauri/tauri.conf.json", { ...config, mainBinaryName: "测试工具_v0.2.0" }, "tauri.conf.json 的 mainBinaryName"],
  ["package.json", { version: "0.2.0" }, "package.json 的 version"],
  ["package-lock.json", { version: "0.2.0", packages: { "": { version: "0.1.0" } } }, "package-lock.json 的顶层 version"],
  ["package-lock.json", { version: "0.1.0", packages: { "": { version: "0.2.0" } } }, "package-lock.json 的根包 version"],
]) {
  test(`发行版本门禁拒绝不一致的 ${label}，保留已有交付文件`, (t) => {
    const { destination, collect, write } = fixture(t, { release: true });
    writeFileSync(destination, "原始发行");
    write(path, content);
    assert.throws(() => collect(), (error) => error.message.includes(`${label} 必须与 Cargo 版本一致`));
    assert.equal(readFileSync(destination, "utf8"), "原始发行");
  });
}
