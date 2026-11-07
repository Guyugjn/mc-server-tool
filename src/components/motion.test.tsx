/**
 * 动效层的行为测试。
 *
 * ── 为什么动效也要测 ──
 *
 * 「动画」通常被当作纯视觉的、不需要测试的东西。这个项目里不行，
 * 因为这里的动效**承担了状态语义**，它们坏掉时的表现不是「不好看」，
 * 而是「功能看起来坏了」：
 *
 *   1. 视图切换的 opacity 归零 → 用户点「设置」看到一片空白
 *      （历史上真的发生过，见 Settings.tsx 的注释）；
 *   2. 模态的退出动画缺失 → 关闭时面板瞬间消失，用户以为界面崩了；
 *   3. 减少动效未生效 → 前庭功能障碍用户无法使用。
 *
 * 所以这一组测试钉的是**语义**，不是像素：
 *   · 元素在不在 DOM 里
 *   · 关闭时是否进入了「退出中」状态而不是立刻消失
 *   · 减少动效时选的是不是精简变体
 *
 * ⚠ 不测动画时长与曲线。那些是设计参数，会变；
 * 把它们写进断言只会让每次调参数都要改测试，而测试并不能证明
 * 「时长对不对」——那只能靠人看。
 */

import { describe, expect, it, beforeEach, afterEach, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import { useState } from "react";
import { 条件区块, 数字跳动, 淡入视图 } from "./motion";
import { 时长, 缓动, 位移, 弹出, 减少_弹出, 选变体 } from "../lib/motion";

beforeEach(() => {
  vi.restoreAllMocks();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

/* ───────────────────────── 令牌本身 ───────────────────────── */

describe("动效令牌", () => {
  it("时长上限不超过 260ms —— 超过它会被读成「卡了一下」", () => {
    for (const [名, 值] of Object.entries(时长)) {
      expect(值, `时长.${名}`).toBeLessThanOrEqual(0.26);
    }
  });

  it("时长都是正数、且按档递增", () => {
    expect(时长.instant).toBeGreaterThan(0);
    expect(时长.instant).toBeLessThan(时长.fast);
    expect(时长.fast).toBeLessThan(时长.base);
    expect(时长.base).toBeLessThan(时长.slow);
  });

  it("位移只有 4 / 8 两档，不出现 6 / 10 / 14 这些值", () => {
    expect(Object.values(位移).sort((a, b) => a - b)).toEqual([4, 8]);
  });

  it("每条缓动曲线都是 4 个控制点，且 x 在 0–1 之间（否则浏览器会丢帧）", () => {
    for (const [名, 曲线] of Object.entries(缓动)) {
      expect(曲线, `缓动.${名}`).toHaveLength(4);
      // cubic-bezier 的 x1 / x2 必须在 [0,1]，y 可以超出（那是回弹）
      expect(曲线[0], `缓动.${名} x1`).toBeGreaterThanOrEqual(0);
      expect(曲线[0], `缓动.${名} x1`).toBeLessThanOrEqual(1);
      expect(曲线[2], `缓动.${名} x2`).toBeGreaterThanOrEqual(0);
      expect(曲线[2], `缓动.${名} x2`).toBeLessThanOrEqual(1);
    }
  });

  it("精简变体不含 scale / y —— 「减少动效」必须真的去掉位移与缩放", () => {
    expect(减少_弹出).not.toHaveProperty("initial.scale");
    expect(减少_弹出).not.toHaveProperty("animate.scale");
    // 正常变体反过来必须有，否则这个测试就是在自证空气
    expect(弹出.initial).toHaveProperty("scale");
    expect(弹出.animate).toHaveProperty("scale");
  });
});

/* ───────────────────────── 条件区块 ───────────────────────── */

describe("条件区块：插入/移除时不瞬间跳变", () => {
  it("show=false 时完全不渲染（不能留一个空壳占位）", () => {
    const { container } = render(
      <条件区块 show={false}>
        <p>内容</p>
      </条件区块>,
    );
    expect(container.textContent).toBe("");
  });

  it("show=true 时渲染内容", () => {
    render(
      <条件区块 show>
        <p>内容</p>
      </条件区块>,
    );
    expect(screen.getByText("内容")).toBeTruthy();
  });

  it("从 true 切到 false：元素**不立刻消失**，而是进入退出过渡", async () => {
    function Page() {
      const [show, setShow] = useState(true);
      return (
        <>
          <button type="button" onClick={() => setShow(false)}>
            收起
          </button>
          <条件区块 show={show}>
            <p>内容</p>
          </条件区块>
        </>
      );
    }

    render(<Page />);
    expect(screen.getByText("内容")).toBeTruthy();

    await act(async () => {
      screen.getByText("收起").click();
    });

    /*
     * 关键断言：文本**仍然在 DOM 里**。
     * 这说明 AnimatePresence 接住了这次移除，正在播放退出动画。
     * 如果实现改回 `{show && <div>}`，这一条会立刻失败——
     * 而那正是「关闭时元素瞬间消失」这个缺陷的形态。
     */
    expect(screen.queryByText("内容")).not.toBeNull();
  });
});

/* ───────────────────────── 视图切换 ───────────────────────── */

describe("视图切换：opacity 不被 CSS 抢走", () => {
  it("渲染后元素可见（不是停在 opacity: 0）", () => {
    render(
      <淡入视图 viewKey="a">
        <p>页面 A</p>
      </淡入视图>,
    );

    const 页 = screen.getByText("页面 A").parentElement!;
    /*
     * ⚠ 这一条守的是历史事故：`.view-fade` 把 `opacity: 0` 写在 CSS 里，
     * 靠 JS 加类推到 1。少了那一步，整页永远透明。
     *
     * jsdom 不跑动画，所以这里只验「元素存在且没有被内联成 0」。
     * 真正的「动画是否播放」只能在真机上看——测试不假装能验它。
     */
    expect(页).toBeTruthy();
    expect(页.style.opacity === "" || 页.style.opacity === "1").toBe(true);
  });

  it("viewKey 变化后仍渲染新内容（AnimatePresence 不会把新内容吃掉）", async () => {
    function Page() {
      const [k, setK] = useState("a");
      return (
        <>
          <button type="button" onClick={() => setK("b")}>
            切换
          </button>
          <淡入视图 viewKey={k}>
            <p>{`页面 ${k}`}</p>
          </淡入视图>
        </>
      );
    }

    render(<Page />);
    expect(screen.getByText("页面 a")).toBeTruthy();

    await act(async () => {
      screen.getByText("切换").click();
    });

    // mode="wait" 下新内容会等旧内容退出完才进来，所以用 findBy
    expect(await screen.findByText("页面 b")).toBeTruthy();
  });
});

/* ───────────────────────── 数字跳动 ───────────────────────── */

describe("数字跳动：值变化时不丢字", () => {
  it("初次渲染显示原值", () => {
    render(<数字跳动 value={128}>128</数字跳动>);
    expect(screen.getByText("128")).toBeTruthy();
  });

  it("值变化后显示新值（不是两个都在，也不是旧的留着）", async () => {
    function Page() {
      const [v, setV] = useState(35);
      return (
        <>
          <button type="button" onClick={() => setV(128)}>
            更新
          </button>
          <数字跳动 value={v}>{v}</数字跳动>
        </>
      );
    }

    render(<Page />);
    expect(screen.getByText("35")).toBeTruthy();

    await act(async () => {
      screen.getByText("更新").click();
    });

    expect(screen.getByText("128")).toBeTruthy();
    expect(screen.queryByText("35")).toBeNull();
  });
});

/* ───────────────────────── 减少动效 ───────────────────────── */

describe("减少动效：变体选择是纯逻辑，可以精确验证", () => {
  /**
   * ── 这一组为什么只测「选变体」，不测「实际动画」──
   *
   * 我试过两条路，都**不可靠**，记在这里免得下一个人重走：
   *
   * 1. **stub matchMedia + 渲染组件，断言行内 height** —— 验不出来。
   *    jsdom 不跑动画引擎，motion 在两条分支下都直接把终值写上，
   *    正常模式与减少动效模式渲染出的 DOM 完全一样。
   *
   * 2. **`vi.resetModules()` 后动态 import 重取 `useReducedMotion`** —— 也验不出来。
   *    文件顶部那句静态 `import` 已经把模块拉进 registry，
   *    `resetModules` 只影响之后的动态 import；而这个 hook 依赖的
   *    `motion-dom` 里的 `hasReducedMotionListener` 是**模块级全局标志**，
   *    一旦被任何一次调用置 true，就永远不再读 matchMedia。
   *    表现就是「stub 了 true 却仍返回 false」。
   *
   * 3. **直接测我们自己的纯函数 `选变体`** —— 这条可靠，且是真正属于
   *    **我们的**那部分逻辑：给定 `reduce` 该用哪一组变体。
   *    至于「reduce 的值从哪来」，那是 motion 库内部的事，
   *    我们不该、也没能力在单测里替它作证。
   *
   * ⚠ 「系统开了减少动效之后，界面上真的没有位移了」这条**只能真机验证**。
   * 测试不假装能验它——假装的代价是：真出问题时测试是绿的。
   *
   * ⚠ 另有一条**产品级限制**必须记住（不是 bug，是库的取舍）：
   * `useReducedMotion` 只在首次调用时读一次 matchMedia 并用 `useState` 缓存，
   * 之后**不随系统设置变化重渲染**（源码里留着 TODO 承认这一点）。
   * 所以用户在应用运行期间切换系统偏好，要重启才生效。
   */
  it("减少动效时选精简变体", () => {
    const v = 选变体(true, 弹出, 减少_弹出);
    expect(v).toBe(减少_弹出);
    expect(v).not.toHaveProperty("animate.scale");
  });

  it("正常时选完整变体", () => {
    const v = 选变体(false, 弹出, 减少_弹出);
    expect(v).toBe(弹出);
    expect(v.animate).toHaveProperty("scale", 1);
  });
});
