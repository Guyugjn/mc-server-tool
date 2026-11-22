import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { cn, 类名刻度 } from "./cn";

const 类列表 = (值: string) => 值.split(" ").filter(Boolean);

describe("项目类名输入与覆盖契约", () => {
  it("接收条件对象、嵌套数组、中文业务类并过滤假值", () => {
    expect(cn("布局", ["px-2", [null, false, undefined, "text-body"]], {
      "text-ink": true,
      "bg-danger": false,
      "业务状态": 1,
    })).toBe("布局 px-2 text-body text-ink 业务状态");
    expect(cn(null, undefined, false, "", [], {})).toBe("");
  });

  it("规范空白，业务类只去重而不猜测其属性", () => {
    expect(cn(" 卡片\t布局 ", "布局\n选中 卡片")).toBe("布局 选中 卡片");
    expect(cn("surface-card", "surface-data")).toBe("surface-card surface-data");
  });

  it.each(类名刻度.字号)("%s 与文字颜色独立，且同属性由调用方覆盖", (字号) => {
    expect(cn(`text-${字号}`, "text-ink")).toBe(`text-${字号} text-ink`);
    expect(cn("text-danger", `text-${字号}`)).toBe(`text-danger text-${字号}`);
    expect(cn(`text-${字号} text-ink`, "text-xl text-brand-solid/70")).toBe("text-xl text-brand-solid/70");
  });

  it("字号刻度与样式声明逐项一致", () => {
    const 样式 = readFileSync("src/styles.css", "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const 声明 = [...样式.matchAll(/--text-([a-z]+):/g)].map((匹配) => 匹配[1]);
    expect([...new Set(声明)].sort()).toEqual([...类名刻度.字号].sort());
  });

  it("hover、焦点、响应断点和数据状态分别归并", () => {
    expect(cn("text-ink hover:text-ink sm:text-body", "hover:text-danger sm:text-title"))
      .toBe("text-ink hover:text-danger sm:text-title");
    expect(cn("data-[state=checked]:bg-keep", "data-[state=unchecked]:bg-faint", "data-[state=checked]:bg-brand-solid"))
      .toBe("data-[state=unchecked]:bg-faint data-[state=checked]:bg-brand-solid");
    expect(cn("hover:focus:px-2", "focus:hover:px-4")).toBe("focus:hover:px-4");
    expect(cn("text-ink!", "text-danger")).toBe("text-ink! text-danger");
  });

  it("padding 保留未覆盖轴，较后的全量声明覆盖所有单边", () => {
    expect(cn("p-4", "px-2", "pl-1")).toBe("p-4 px-2 pl-1");
    expect(cn("px-2 py-3 pl-1", "p-5")).toBe("p-5");
    expect(cn("px-card py-section", "px-gutter")).toBe("py-section px-gutter");
    expect(cn("p-3 hover:px-2", "hover:px-4")).toBe("p-3 hover:px-4");
  });

  it("任意值依照长度/颜色提示归组并保留独立属性", () => {
    expect(cn("text-body text-ink", "text-[length:var(--字号)] text-[color:var(--字色)]"))
      .toBe("text-[length:var(--字号)] text-[color:var(--字色)]");
    expect(cn("rounded-[var(--radius-card)] px-[13px]", "rounded-[6px] px-[17px]"))
      .toBe("rounded-[6px] px-[17px]");
    expect(cn("[mask-type:luminance]", "[mask-type:alpha]", "[color:red]"))
      .toBe("[mask-type:alpha] [color:red]");
  });

  it("组件常用组合由最后的调用方控制且重复归并幂等", () => {
    const 结果 = cn("ui-button h-9 px-3.5 text-body text-ink", "h-7 px-5 text-meta text-danger");
    expect(类列表(结果)).toEqual(["ui-button", "h-7", "px-5", "text-meta", "text-danger"]);
    expect(cn(结果, 结果)).toBe(结果);
  });
});
