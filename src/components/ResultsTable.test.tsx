/**
 * 结果表与详情面板的交互回归测试。
 *
 * 钉的是文档第 10.1 节的键盘契约与第 11 节的两条 P2：
 *
 * 1. **键盘可展开**（P1「结果表行无法完整键盘操作」）
 *    展开动作在首列的独立按钮里，`aria-expanded` 跟着走。
 *    不给 `<tr>` 加 `tabIndex`——那会让行内链接与行展开争夺 Enter 语义，
 *    而给整行 `role="button"` 又会让表格失去 `row` 语义。
 *
 * 2. **Escape 关闭 + 焦点回收**
 *    关闭后焦点必须回到触发的那个展开按钮，而不是掉回文档开头。
 *
 * 3. **搜索清除按钮**
 *    有输入才出现，点击清空并**保持焦点**在输入框上。
 *
 * 这些行为在 `tsc` 与打包里都看不出来——类型对了、构建绿了，
 * 键盘用户照样可能完全用不了这个界面。所以单独钉一遍。
 */

import { describe, expect, it, beforeEach, afterEach, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { ResultsTable, DetailPanel } from "./ResultsTable";
import { t } from "../i18n";
import { useApp } from "../store/app";
import type { ModProfile, ScanResult } from "../lib/types";

/** 造一个够用的假档案 */
function makeProfile(over: Partial<ModProfile> & { id: string }): ModProfile {
  return {
    file_name: `${over.id}.jar`,
    file_path: `D:/mods/${over.id}.jar`,
    file_size: 1024,
    loader: "fabric",
    metadata_origin: "fabric.mod.json",
    descriptor_read: true,
    warnings: [],
    nested_jars: 0,
    mod_id: over.id,
    display_name: over.id,
    description: "",
    version: "1.0.0",
    declared_environment: null,
    entrypoints: [],
    dependency_sides: [],
    readable: true,
    read_error: null,
    verdict: {
      requirement: "unresolved",
      supporting: [
        {
          provider: "modrinth",
          provider_label: "Modrinth",
          supports: "both-sides",
          confidence: "certain",
          rationale: "作者声明两端都需要",
          elapsed_ms: 120,
        },
      ],
      dissenting: [],
      inconclusive: [],
    },
    overridden: false,
    ...over,
  };
}

const 示例 = makeProfile({ id: "jei", display_name: "Just Enough Items" });
const ONE = { ...示例, verdict: { ...示例.verdict, requirement: "both-sides" as const } };
const TWO = makeProfile({
  id: "sodium",
  display_name: "Sodium",
  verdict: {
    requirement: "display-only",
    supporting: [
      {
        provider: "modrinth",
        provider_label: "Modrinth",
        supports: "display-only",
        confidence: "probable",
        rationale: "渲染优化，仅客户端",
        elapsed_ms: 90,
      },
    ],
    dissenting: [],
    inconclusive: [],
  },
});

const RESULT: ScanResult = {
  run_id: 7,
  profiles: [ONE, TWO],
  summary: {
    total: 2,
    both_sides: 1,
    display_only: 1,
    unresolved: 0,
    contested: 0,
    damaged: 0,
    elapsed_ms: 38000,
  },
  cancelled: false,
  finished_at: "2026-10-31T12:00:00Z",
  directory: "D:/整合包/mods",
};

it("分类结果不在每行重复摆放快捷按钮，扫描警告按需展开", () => {
  useApp.setState({ result: { ...RESULT, warnings: ["结果保存警告", "发现无法读取的子项"] }, scanning: false });
  render(<ResultsTable compactEmpty />);
  expect(screen.getByText("Just Enough Items")).toBeTruthy();
  expect(screen.queryByRole("button", { name: t("table.action.copyName", { name: "Just Enough Items" }) })).toBeNull();
  expect(screen.queryByRole("button", { name: t("table.action.searchMcmod", { name: "Just Enough Items" }) })).toBeNull();
  expect(screen.getAllByRole("status").some((item) => item.textContent === "结果保存警告")).toBe(true);
  const 警告 = screen.getByText(t("results.scanWarnings", { count: 1 }));
  expect(警告.closest("details")?.open).toBe(false);
  fireEvent.click(警告);
  expect(警告.closest("details")?.open).toBe(true);
  expect(screen.getByText("发现无法读取的子项")).toBeTruthy();
});

beforeEach(() => {
  // store 是模块级单例：每个用例都从一份确定的状态开始，
  // 否则上一个用例留下的筛选/搜索会串到下一个
  act(() => {
    useApp.setState({
      result: RESULT,
      live: RESULT.profiles,
      scanning: false,
      filter: "all",
      search: "",
      inspectingId: null,
      baselineProfiles: RESULT.profiles,
      restored: false,
    });
  });
});

afterEach(() => {
  cleanup();
});

it("分类标签及搜索可叠加筛选，工具栏不显示重复的可见数量区", () => {
  const { container } = render(<ResultsTable />);
  const search = screen.getByRole("textbox", { name: t("table.searchPlaceholder") });
  const client = screen.getByRole("tab", { name: /仅客户端/ });
  const expectNoCount = () => {
    expect(container.querySelector(".results-visible-count")).toBeNull();
    expect(screen.queryByText(/^当前显示/)).toBeNull();
  };

  expectNoCount();
  fireEvent.click(client);
  expect(client.getAttribute("aria-selected")).toBe("true");
  expect(screen.queryByText("Just Enough Items")).toBeNull();
  expect(screen.getByText("Sodium")).toBeTruthy();
  expectNoCount();

  fireEvent.change(search, { target: { value: "jei" } });
  expect(screen.queryByText("Sodium")).toBeNull();
  expect(screen.getByText(/没有找到.*jei/)).toBeTruthy();
  expectNoCount();
});

describe("PRF-39A30：扫描期结果排序", () => {
  it("扫描中保留到达顺序，结束后才按分类与名称排序", () => {
    const zeta = makeProfile({ id: "zeta", display_name: "斑马" });
    const alpha = makeProfile({ id: "alpha", display_name: "阿尔法" });
    const profiles = [zeta, alpha];
    useApp.setState({ scanning: true, result: null, live: profiles });
    const { container } = render(<ResultsTable />);
    const ids = () => Array.from(container.querySelectorAll("[data-expand-for]")).map((button) => button.getAttribute("data-expand-for"));
    expect(ids()).toEqual(["zeta", "alpha"]);
    act(() => { useApp.setState({ scanning: false, result: { ...RESULT, profiles } }); });
    expect(ids()).toEqual(["alpha", "zeta"]);
  });

  it("扫描期间搜索与分类过滤仍按源顺序，结束后按类别及中文名称排序", () => {
    const verdict = (requirement: ModProfile["verdict"]["requirement"]) => ({ requirement, supporting: [], dissenting: [], inconclusive: [] });
    const profiles = [
      makeProfile({ id: "zeta", display_name: "测试斑马" }),
      makeProfile({ id: "client", display_name: "测试客户端", verdict: verdict("display-only") }),
      makeProfile({ id: "alpha", display_name: "测试阿尔法" }),
      makeProfile({ id: "optional", display_name: "测试可选", verdict: verdict("server-optional") }),
      makeProfile({ id: "both", display_name: "测试两端", verdict: verdict("both-sides") }),
    ];
    useApp.setState({ scanning: true, result: null, live: profiles, search: "测试", filter: "unresolved" });
    const { container } = render(<ResultsTable />);
    const ids = () => Array.from(container.querySelectorAll("[data-expand-for]")).map((button) => button.getAttribute("data-expand-for"));
    expect(ids()).toEqual(["zeta", "alpha"]);
    act(() => { useApp.setState({ filter: "all" }); });
    expect(ids()).toEqual(["zeta", "client", "alpha", "optional", "both"]);
    act(() => { useApp.setState({ scanning: false, result: { ...RESULT, profiles } }); });
    expect(ids()).toEqual(["alpha", "zeta", "both", "optional", "client"]);
    fireEvent.click(screen.getByRole("tab", { name: /服务端可选.*1/ }));
    expect(ids()).toEqual(["optional"]);
  });
});

describe("分类结果表：列结构", () => {
  it("列定义、表头和数据对齐，加载器与来源档位不另占列", () => {
    render(<ResultsTable />);
    const table = screen.getByRole("table");
    const headings = within(table).getAllByRole("columnheader");
    expect(headings.map((heading) => heading.textContent)).toEqual(["展开", "模组", "分类", "判定依据", "来源"]);
    expect(headings.every((heading) => heading.getAttribute("scope") === "col")).toBe(true);
    expect(table.querySelectorAll("colgroup col")).toHaveLength(headings.length);
    const row = screen.getByText(ONE.display_name).closest("tr")!;
    const cells = within(row).getAllByRole("cell");
    expect(cells).toHaveLength(headings.length);
    expect(cells[1]?.textContent).toContain("Fabric");
    expect(cells[3]?.textContent).toBe("作者声明两端都需要");
    expect(cells[4]?.textContent).toBe("Modrinth确定");
  });

  it("完整中文名称、文件名和依据不因视觉省略丢失，无结果横跨全部列", () => {
    const display_name = "带中文和 English 的长模组名称".repeat(9);
    const file_name = `${"中文组件-a-long-neoforge-name-".repeat(8)}1.21.jar`;
    useApp.setState({ result: { ...RESULT, profiles: [{ ...ONE, display_name, file_name }] } });
    render(<ResultsTable />);
    expect(screen.getByTitle(display_name).textContent).toBe(display_name);
    expect(screen.getByTitle(file_name).textContent).toBe(file_name);
    expect(screen.getByTitle("作者声明两端都需要").textContent).toBe("作者声明两端都需要");
    act(() => useApp.setState({ search: "不存在的模组" }));
    expect(screen.getByRole("cell").getAttribute("colspan")).toBe("5");
  });
});

describe("扫描成功警告", () => {
  it("保存警告在成功结果内持续可见，下一轮扫描不展示旧警告", () => {
    useApp.setState({ result: { ...RESULT, warnings: ["结果保存失败，请导出备份"] } });
    render(<ResultsTable />);
    expect(screen.getByRole("status").textContent).toContain("结果保存失败，请导出备份");
    act(() => { useApp.setState({ scanning: true, result: null }); });
    expect(screen.queryByText("结果保存失败，请导出备份")).toBeNull();
    act(() => { useApp.setState({ scanning: false, result: RESULT }); });
    expect(screen.queryByText("结果保存失败，请导出备份")).toBeNull();
  });
});

describe("结果表：键盘可展开", () => {
  it("首列有独立展开按钮，aria-expanded 随展开状态变化", async () => {
    render(<ResultsTable />);

    const buttons = await screen.findAllByRole("button", { name: /展开详情/ });
    expect(buttons.length).toBe(2);
    // 初始都未展开
    for (const b of buttons) {
      expect(b.getAttribute("aria-expanded")).toBe("false");
    }
  });

  it("Enter / Space 能触发展开（按钮天然支持，不需要额外的 keydown）", async () => {
    render(<ResultsTable />);

    const button = (await screen.findAllByRole("button", {
      name: /展开详情/,
    }))[0]!;

    // `<button>` 的键盘激活由浏览器实现；jsdom 不会替我们派发 click，
    // 所以这里断言的是「它确实是一个 button」这一前提 + 点击路径生效
    expect(button.tagName).toBe("BUTTON");

    await act(async () => {
      fireEvent.click(button);
    });

    // 展开后：该行的按钮变成「收起详情」，且 aria-expanded 为 true
    await waitFor(() => {
      const after = screen.getAllByRole("button", { name: /收起详情/ });
      expect(after.length).toBe(1);
      expect(after[0]!.getAttribute("aria-expanded")).toBe("true");
    });
  });

  it("展开按钮点击不会因为冒泡被整行再点一次（点一次只切换一次）", async () => {
    render(<ResultsTable />);

    const button = (await screen.findAllByRole("button", {
      name: /展开详情/,
    }))[0]!;

    await act(async () => {
      fireEvent.click(button);
    });

    // 若冒泡到 <tr>，第二次 toggle 会把它又关掉，这里就会是 2 个「展开」而不是 1 个「收起」
    await waitFor(() => {
      expect(useApp.getState().inspectingId).toBe(ONE.id);
    });
  });

  it("行内可交互元素自己挡住冒泡（来源链接不触发行展开）", async () => {
    // 详情面板里的来源按钮与表格行是两棵子树，这里只验证表格侧的按钮
    render(<ResultsTable />);
    const button = (await screen.findAllByRole("button", {
      name: /展开详情/,
    }))[0]!;

    const event = new MouseEvent("click", { bubbles: true, cancelable: true });
    const stopSpy = { called: false };
    const original = event.stopPropagation.bind(event);
    event.stopPropagation = () => {
      stopSpy.called = true;
      original();
    };

    await act(async () => {
      button.dispatchEvent(event);
    });

    expect(stopSpy.called).toBe(true);
  });
});

describe("待确认的原因说明", () => {
  it("用结构化证据显示打包和网络原因，不靠关键字猜测", () => {
    const hint = { provider: "其他来源", provider_label: "其他来源", supports: null, confidence: "hint" as const, rationale: "查验细节", elapsed_ms: 0 };
    const profile = makeProfile({
      id: "多模组",
      verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [
        { ...hint, provider: "multi-mod-archive" },
        { ...hint, kind: "rate-limited" },
      ] },
    });
    useApp.setState({ result: { ...RESULT, profiles: [profile] } });
    const table = render(<ResultsTable />);
    expect(screen.getByText("多模组打包，无法对整个文件定论")).toBeTruthy();
    table.unmount();
    render(<DetailPanel profile={profile} onClose={() => {}} />);
    expect(screen.getByRole("heading", { name: "待确认原因" })).toBeTruthy();
    expect(screen.getByText("多模组打包，无法对整个文件定论")).toBeTruthy();
    expect(screen.getByText("部分来源查询失败、被限流或需要验证")).toBeTruthy();
  });

  it("扫描进行中不把未查完当成缺证据，旧存档不从文案推测网络失败", () => {
    const profile = makeProfile({
      id: "旧档案",
      verdict: { requirement: "unresolved", supporting: [], dissenting: [], inconclusive: [
        { provider: "其他来源", provider_label: "其他来源", supports: null, confidence: "hint", rationale: "网络请求失败", elapsed_ms: 0 },
      ] },
    });
    useApp.setState({ live: [profile], result: { ...RESULT, profiles: [profile] }, scanning: true });
    render(<ResultsTable />);
    expect(screen.getByText("暂未确定，分类仍在进行")).toBeTruthy();
    act(() => useApp.setState({ scanning: false }));
    expect(screen.getByText("现有依据不足以判断服务端是否需要")).toBeTruthy();
    expect(screen.queryByText("部分来源查询失败、被限流或需要验证")).toBeNull();
  });
  it("依赖提示进入关注筛选并在表格显示", async () => {
    const profile = makeProfile({
      id: "依赖模组",
      verdict: {
        requirement: "display-only",
        supporting: [],
        dissenting: [],
        inconclusive: [{ provider: "dependency-rescue", provider_label: "依赖提示", supports: null, confidence: "hint", rationale: "依赖关系需要核对", elapsed_ms: 0 }],
      },
    });
    act(() => useApp.setState({ live: [profile], result: { ...RESULT, profiles: [profile] } }));
    render(<ResultsTable attentionOnly />);
    expect(await screen.findByLabelText("依赖关系需要核对")).toBeTruthy();
  });

  it("表格和详情都提示来源冲突，而不是说没有结论", async () => {
    const profile = makeProfile({
      id: "conflict",
      verdict: {
        requirement: "unresolved",
        supporting: [],
        dissenting: [
          { provider: "甲", provider_label: "来源甲", supports: "both-sides", confidence: "probable", rationale: "服务端需要", elapsed_ms: 0 },
          { provider: "乙", provider_label: "来源乙", supports: "display-only", confidence: "probable", rationale: "服务端不支持", elapsed_ms: 0 },
        ],
        inconclusive: [],
      },
    });
    act(() => useApp.setState({ live: [profile], result: { ...RESULT, profiles: [profile] } }));
    const { unmount } = render(<ResultsTable />);
    expect(await screen.findByText("来源之间存在分歧")).toBeTruthy();
    expect(screen.queryByText("所有来源都没有给出结论")).toBeNull();
    unmount();
    render(<DetailPanel profile={profile} onClose={() => {}} />);
    expect(screen.getByText("互相冲突的依据")).toBeTruthy();
    expect(screen.getByText("服务端需要")).toBeTruthy();
    expect(screen.getByText("服务端不支持")).toBeTruthy();
  });
});

describe("详情面板：关闭与焦点回收", () => {
  it("role=dialog + aria-modal 且 aria-labelledby 指向标题", async () => {
    render(<DetailPanel profile={ONE} onClose={() => {}} />);

    // ⚠ 第二十五轮：详情从「右侧栏」改成「居中模态」，role 也随之改变。
    // 旧断言查 `complementary`（补充性区域），那是「与主内容并排」的语义；
    // 模态是**阻断式**的，必须 `dialog` + `aria-modal`，
    // 否则屏幕阅读器仍会把后面的表格读成可访问内容。
    const panel = await screen.findByRole("dialog");
    expect(panel.getAttribute("aria-modal")).toBe("true");

    const labelledBy = panel.getAttribute("aria-labelledby");
    expect(labelledBy).toBeTruthy();

    const heading = document.getElementById(labelledBy!);
    expect(heading).not.toBeNull();
    expect(heading!.textContent).toBe("Just Enough Items");
  });

  it("打开时焦点落在标题上", async () => {
    render(<DetailPanel profile={ONE} onClose={() => {}} />);

    await waitFor(() => {
      expect(document.activeElement?.tagName).toBe("H2");
    });
  });

  it("点击遮罩子层关闭，面板内拖选与点击不误关", () => {
    let closed = 0;
    const { container } = render(<DetailPanel profile={ONE} onClose={() => (closed += 1)} />);
    fireEvent.mouseDown(screen.getByRole("dialog"));
    expect(closed).toBe(0);
    fireEvent.mouseDown(container.querySelector(".detail-modal-scrim")!);
    expect(closed).toBe(1);
  });

  it("隐藏详情副本不抢焦点也不响应 Escape", () => {
    let hiddenClosed = 0;
    let activeClosed = 0;
    render(<>
      <DetailPanel profile={ONE} onClose={() => (activeClosed += 1)} />
      <div hidden inert aria-hidden="true"><DetailPanel profile={ONE} onClose={() => (hiddenClosed += 1)} /></div>
    </>);
    const activeDialog = screen.getByRole("dialog");
    expect(activeDialog.contains(document.activeElement)).toBe(true);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(activeClosed).toBe(1);
    expect(hiddenClosed).toBe(0);
  });

  it("详情内 Tab 与 Shift+Tab 不逃到背景控件", () => {
    render(<><button>背景按钮</button><DetailPanel profile={ONE} onClose={() => {}} /></>);
    const dialog = screen.getByRole("dialog");
    const buttons = dialog.querySelectorAll<HTMLButtonElement>("button");
    const first = buttons[0]!;
    const note = screen.getByRole("textbox");
    note.focus();
    fireEvent.keyDown(note, { key: "Tab" });
    expect(document.activeElement).toBe(first);
    fireEvent.keyDown(first, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(note);
  });

  it("Escape 触发关闭", async () => {
    let closed = 0;
    render(<DetailPanel profile={ONE} onClose={() => (closed += 1)} />);

    await act(async () => {
      fireEvent.keyDown(document, { key: "Escape" });
    });

    expect(closed).toBe(1);
  });

  it("在备注框里按 Escape 只退出输入，不关面板（避免一键毁掉输入）", async () => {
    let closed = 0;
    render(<DetailPanel profile={ONE} onClose={() => (closed += 1)} />);

    const note = await screen.findByPlaceholderText(/记录判定理由/);
    note.focus();

    await act(async () => {
      fireEvent.keyDown(note, { key: "Escape" });
    });

    expect(closed).toBe(0);
    expect(document.activeElement).not.toBe(note);
  });

  it("关闭后焦点回到触发的展开按钮", async () => {
    // 表格 + 详情一起渲染，模拟真实页面里的结构
    function Page() {
      const inspectingId = useApp((s) => s.inspectingId);
      const inspect = useApp((s) => s.inspect);
      const profile = RESULT.profiles.find((p) => p.id === inspectingId) ?? null;
      return (
        <div>
          <ResultsTable />
          {profile && <DetailPanel profile={profile} onClose={() => inspect(null)} />}
        </div>
      );
    }

    render(<Page />);

    const button = (await screen.findAllByRole("button", {
      name: /展开详情/,
    }))[0]!;

    // 先用真实焦点定位，模拟键盘用户
    button.focus();
    expect(document.activeElement).toBe(button);

    await act(async () => {
      fireEvent.click(button);
    });

    await screen.findByRole("dialog");

    await act(async () => {
      fireEvent.keyDown(document, { key: "Escape" });
    });

    // requestAnimationFrame 之后才回收焦点
    await waitFor(() => {
      expect(document.activeElement?.getAttribute("data-expand-for")).toBe(ONE.id);
    });
  });

  it("分节顺序：改判在元数据之前（用户不必滚动才能看到证据）", async () => {
    render(<DetailPanel profile={ONE} onClose={() => {}} />);

    const panel = await screen.findByRole("dialog");
    const text = panel.textContent ?? "";

    const overrideAt = text.indexOf("改判只在所选范围匹配时生效");
    const supportingAt = text.indexOf("支撑依据");
    const metaAt = text.indexOf("元数据");

    expect(overrideAt).toBeGreaterThan(-1);
    expect(supportingAt).toBeGreaterThan(-1);
    expect(metaAt).toBeGreaterThan(-1);
    // 改判 → 证据 → 元数据
    expect(overrideAt).toBeLessThan(supportingAt);
    expect(supportingAt).toBeLessThan(metaAt);
  });
});

describe("搜索：清除按钮", () => {
  it("空匹配提示中的清除搜索不改变关注筛选", () => {
    const changeAttention = vi.fn();
    act(() => useApp.setState({ search: "不存在的模组" }));
    render(<ResultsTable attentionOnly onAttentionOnlyChange={changeAttention} />);
    const buttons = screen.getAllByRole("button", { name: "清除搜索" });
    fireEvent.click(buttons[buttons.length - 1]!);
    expect(useApp.getState().search).toBe("");
    expect(changeAttention).not.toHaveBeenCalled();
  });

  it("没有输入时不显示清除按钮", async () => {
    render(<ResultsTable />);
    await screen.findAllByRole("button", { name: /展开详情/ });
    expect(screen.queryByRole("button", { name: "清除搜索" })).toBeNull();
  });

  it("有输入时出现清除按钮，点击后清空并保持焦点在输入框", async () => {
    render(<ResultsTable />);

    const input = screen.getByRole<HTMLInputElement>("textbox", { name: t("table.searchPlaceholder") });

    await act(async () => {
      fireEvent.change(input, { target: { value: "jei" } });
    });

    const clear = await screen.findByRole("button", { name: "清除搜索" });

    await act(async () => {
      fireEvent.click(clear);
    });

    expect(useApp.getState().search).toBe("");
    expect(document.activeElement).toBe(input);
  });
});
