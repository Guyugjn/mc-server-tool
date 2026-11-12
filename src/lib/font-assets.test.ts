import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { brotliDecompressSync } from "node:zlib";
import { describe, expect, it } from "vitest";

const 字体目录 = "src/assets/fonts/";
const 字体 = readFileSync(`${字体目录}NotoSansSC-VF.woff2`);
const 样式 = readFileSync("src/fonts.css", "utf8");
const 标准表标签 = "cmap head hhea hmtx maxp name OS/2 post cvt_ fpgm glyf loca prep CFF_ VORG EBDT EBLC gasp hdmx kern LTSH PCLT VDMX vhea vmtx BASE GDEF GPOS GSUB EBSC JSTF MATH CBDT CBLC COLR CPAL SVG_ sbix acnt avar bdat bloc bsln cvar fdsc feat fmtx fvar gvar hsty just lcar mort morx opbd prop trak Zapf Silf Glat Gloc Feat Sill"
  .split(" ")
  .map((标签) => 标签.replace(/_$/, " "));

// 只读取未变换的字符映射、字重轴等表；不尝试解码轮廓变换。
function 读取字体表(): Map<string, Buffer> {
  let 游标 = 48;
  function 读取整数(): number {
    let 结果 = 0;
    for (let 次数 = 0; 次数 < 5; 次数 += 1) {
      const 字节 = 字体[游标++];
      if (字节 === undefined) throw new Error("字体目录被截断");
      结果 = 结果 * 128 + (字节 & 0x7f);
      if (!(字节 & 0x80)) return 结果;
    }
    throw new Error("字体目录整数超限");
  }
  const 目录: { 标签: string; 长度: number; 已变换: boolean }[] = [];
  for (let 索引 = 0; 索引 < 字体.readUInt16BE(12); 索引 += 1) {
    const 标志 = 字体[游标++];
    if (标志 === undefined) throw new Error("字体表标志被截断");
    const 标签索引 = 标志 & 0x3f;
    const 标签 = 标签索引 === 63
      ? 字体.toString("ascii", 游标, (游标 += 4))
      : 标准表标签[标签索引];
    if (!标签) throw new Error("字体表标签无效");
    const 长度 = 读取整数();
    const 变换版本 = 标志 >>> 6;
    const 已变换 = 标签 === "glyf" || 标签 === "loca" ? 变换版本 === 0 : 变换版本 !== 0;
    目录.push({ 标签, 长度: 已变换 ? 读取整数() : 长度, 已变换 });
  }
  const 解压 = brotliDecompressSync(字体.subarray(游标, 游标 + 字体.readUInt32BE(20)));
  const 表 = new Map<string, Buffer>();
  let 偏移 = 0;
  for (const 条目 of 目录) {
    if (!条目.已变换) 表.set(条目.标签, 解压.subarray(偏移, 偏移 + 条目.长度));
    偏移 += 条目.长度;
  }
  expect(偏移).toBe(解压.length);
  return 表;
}

const 字体表 = 读取字体表();
function 必需表(标签: string): Buffer {
  const 表 = 字体表.get(标签);
  if (!表) throw new Error(`字体缺少 ${标签} 表`);
  return 表;
}

function 字符映射(): Set<number> {
  const 表 = 必需表("cmap");
  for (let 索引 = 0; 索引 < 表.readUInt16BE(2); 索引 += 1) {
    const 偏移 = 表.readUInt32BE(4 + 索引 * 8 + 4);
    if (表.readUInt16BE(偏移) !== 12) continue;
    const 字符 = new Set<number>();
    for (let 组 = 0; 组 < 表.readUInt32BE(偏移 + 12); 组 += 1) {
      const 起点 = 偏移 + 16 + 组 * 12;
      const 开始 = 表.readUInt32BE(起点);
      const 结束 = 表.readUInt32BE(起点 + 4);
      const 起始字形 = 表.readUInt32BE(起点 + 8);
      for (let 码位 = 开始; 码位 <= 结束; 码位 += 1) {
        if (起始字形 + 码位 - 开始 !== 0) 字符.add(码位);
      }
    }
    return 字符;
  }
  throw new Error("字体缺少完整 Unicode 字符映射");
}
const 已覆盖字符 = 字符映射();

describe("内置中文字体资源", () => {
  it("是固定的完整 WOFF2 资源且不超过八 MiB", () => {
    expect(字体.toString("ascii", 0, 4)).toBe("wOF2");
    expect(字体.readUInt32BE(8)).toBe(字体.length);
    expect(字体.length).toBeLessThan(8 * 1024 * 1024);
    expect(createHash("sha256").update(字体).digest("hex"))
      .toBe("a6dc22d913fbb405e7de5ca15c3f0a6a5a5399de89cb550d84c911e810ed7611");
  });

  it("保留完整分发版本的字形与中文映射，不是拉丁子集", () => {
    expect(必需表("maxp").readUInt16BE(4)).toBe(31036);
    expect(已覆盖字符.size).toBe(30890);
    const 未覆盖 = Array.from({ length: 0xa000 - 0x4e00 }, (_, 序号) => 序号 + 0x4e00)
      .filter((码位) => !已覆盖字符.has(码位));
    expect(未覆盖).toEqual(Array.from({ length: 16 }, (_, 序号) => 0x9ff0 + 序号));
  });

  it("覆盖当前中文词条及工具常用中西文标点", () => {
    const 词条 = readFileSync("src/i18n/zh-CN.ts", "utf8");
    const 待检查 = new Set([...(词条.match(/\p{Script=Han}/gu) ?? []), ..."，。！？：；（）【】《》“”‘’、0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"]);
    expect([...待检查].filter((字符) => !已覆盖字符.has(字符.codePointAt(0)!))).toEqual([]);
  });

  it("提供覆盖常用桌面界面字重的100至900变量轴", () => {
    const 表 = 必需表("fvar");
    const 偏移 = 表.readUInt16BE(4);
    expect(表.readUInt16BE(8)).toBe(1);
    expect(表.toString("ascii", 偏移, 偏移 + 4)).toBe("wght");
    expect(表.readInt32BE(偏移 + 4) / 65536).toBe(100);
    expect(表.readInt32BE(偏移 + 12) / 65536).toBe(900);
  });

  it("只引用随应用打包的字体，使用正常体、变量字重及swap", () => {
    expect(样式).toMatch(/font-family:\s*"Noto Sans SC"/);
    expect(样式).toMatch(/src:\s*url\("\.\/assets\/fonts\/NotoSansSC-VF\.woff2"\)\s*format\("woff2"\)/);
    expect(样式).toMatch(/font-style:\s*normal/);
    expect(样式).toMatch(/font-weight:\s*100 900/);
    expect(样式).toMatch(/font-display:\s*swap/);
    expect(样式).not.toMatch(/https?:|@import|local\(/);
  });

  it("附带许可原文、版权声明及固定官方来源", () => {
    const 许可 = readFileSync(`${字体目录}OFL.txt`, "utf8");
    const 来源 = readFileSync(`${字体目录}来源说明.md`, "utf8");
    expect(许可).toContain("Copyright 2014-2021 Adobe");
    expect(许可).toContain("SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007");
    expect(许可).toContain("OTHER DEALINGS IN THE FONT SOFTWARE.");
    expect(来源).toContain("a85815a42757630ce188fdad368c2dfc444d4773");
    expect(来源).toContain("20,976 / 20,992");
    expect(来源).toContain("OFL.txt");
  });
});
