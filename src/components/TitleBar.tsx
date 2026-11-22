/**
 * 自绘标题栏与无边框窗口的边框手柄。
 *
 * ── 为什么要有这一层 ──
 *
 * 窗口配置是 `decorations: false`：Windows 原生那条「图标 + 标题 + 最小化/最大化/关闭」
 * 的交互栏整条隐藏，改由这里绘制。这样标题栏能跟应用同一套配色与排版，
 * 不会出现「深色界面顶着一根浅色系统标题栏」的割裂感。
 *
 * ── 三个必须自己处理的东西 ──
 *
 * 1. **拖拽与双击最大化。** 用 `data-tauri-drag-region="deep"`，
 *    Tauri 自带的脚本会把它变成拖拽区，双击时调 `internal_toggle_maximize`。
 *    注意 `"deep"` 与裸属性的区别：裸属性只认**直接**点在该元素上，
 *    子元素点不到；`"deep"` 让整个子树都能拖。
 *    按钮这类可交互元素会自动阻断拖拽（脚本里 `isClickableElement` 那条），
 *    所以右侧三个窗口按钮不用额外处理。
 *
 *    ⚠ **`internal_toggle_maximize` 是独立权限。**
 *    它不是 `toggle_maximize`，需要 `core:window:allow-internal-toggle-maximize`。
 *    少了这一条，双击标题栏**完全没反应**——而右侧最大化按钮是好的，
 *    因为按钮走的是 `toggleMaximize()`（另一个命令）。
 *    这种「一半能用一半不能用」最容易让人误判成手势实现错了。
 *    权限清单在 `src-tauri/capabilities/default.json`。
 *
 * 2. **四边与四角的缩放。**
 *    ⚠ 这是无边框窗口最容易漏的一条。tao 的 `WM_NCHITTEST` 处理里，
 *    当窗口带**系统投影**（`shadow: true`）时**只对顶部边缘**返回可缩放，
 *    左右下三边和四个角都不处理——因为带投影的无边框窗口用的是另一套
 *    DWM 路径，系统只给顶部留了拖拽边。
 *    后果是窗口看起来能拉，实际只有上边能拉，用户会以为窗口卡住了。
 *    所以这里铺一圈透明手柄，各自调 `startResizeDragging(方向)`。
 *
 * 3. **最大化状态要跟着变。** 最大化后手柄必须隐藏（否则挡住屏幕边缘的
 *    热区），按钮图标要切成「还原」。Tauri 没有专门的 maximize 事件，
 *    监听 `onResized` 后查一次 `isMaximized()` 是可靠的做法。
 *
 * 浏览器预览（`npm run dev`）里没有窗口 API，全部降级为静态外观，不报错。
 */

import { useCallback, useEffect, useState } from "react";
import clsx from "clsx";
import { Minus, Square, X } from "lucide-react";
import appIcon from "../assets/app-icon.png";
import { useApp } from "../store/app";
import { IN_TAURI } from "../lib/bridge";
import { getTitlebarTone, type TitlebarTone } from "../lib/bridge";
import { t } from "../i18n";
import { isVisualPaused, useVisualPaused } from "../lib/visual-lifecycle";

/** 窗口边框手柄的厚度。与 Windows 默认的可拖拽边一致 */
const RESIZE_EDGE = 5;

/** 八个方向，顺序与 DOM 里的渲染顺序一致 */
type Edge =
  | "North"
  | "South"
  | "East"
  | "West"
  | "NorthWest"
  | "NorthEast"
  | "SouthWest"
  | "SouthEast";

export function TitleBar() {
  const appInfo = useApp((s) => s.appInfo);
  const visualPaused = useVisualPaused();
  const backgroundUrl = useApp((s) => s.backgroundUrl);
  /**
   * 是否启用玻璃。玻璃模式下壁纸会透上来一档，纯色模式下完全被隔绝。
   * 标题栏的反色判定**必须**跟着它走，见下方 `glass` 的用法。
   *
   * ⚠ 它只看 `glass` 开关，**不看 `material`**：毛玻璃与液态玻璃
   * 都让壁纸透出，只有关掉玻璃才是纯色。旧版在这里读四档材质枚举。
   */
  const glassEnabled = useApp((s) => s.config?.ui.glass ?? false);
  /**
   * 影响标题栏合成色的四个显示参数。
   *
   * ⚠⚠ 第二十三轮：**这些必须进依赖，否则拖滑杆后文字不换色。** ⚠⚠
   *
   * 判定走的是「壁纸 × 不透明度 × 压暗 × 面板膜」的合成色（见 palette.rs
   * 的 `ToneContext`）。用户把 `card_opacity` 从 0.62 拖到 1.0，
   * 标题栏底色会从 #5C5C5C 变成 #343639——明暗档可能跨过阈值。
   * 若依赖里只有 `backgroundUrl`，这里就不会重算，文字停在旧档。
   *
   * 取字符串而不是四个独立 selector：`useApp` 用 `Object.is` 比较，
   * 每次返回新对象会让 effect 每帧都跑。
   */
  const toneKey = useApp((s) => {
    const bg = s.config?.ui.background;
    if (!bg) return "";
    return [
      bg.opacity,
      bg.dim,
      s.config?.ui.theme,
      s.config?.ui.glass,
    ].join(":");
  });
  const [maximized, setMaximized] = useState(false);
  const [focused, setFocused] = useState(true);
  /**
   * 标题栏文字/图标的明暗档。
   *
   * `null` = 保持默认外观（面板底色上直接用界面主文字色）。
   * 只有**玻璃模式 + 有壁纸**时才由 `detectTitlebarTone` 采样决定。
   */
  const [tone, setTone] = useState<TitlebarTone | null>(null);
  const glass = glassEnabled;

  /*
   * 壁纸变化时重新判定标题栏明暗档。
   *
   * ⚠⚠ 第十四轮修正的真实缺陷 ⚠⚠
   * 上一版只要**有壁纸**就采样壁纸顶部亮度，并据此给标题栏挂
   * `on-light`（亮背景 → 黑字）。但面板换成实色、铺满窗口之后，
   * 标题栏压在**面板底色**上，壁纸根本不露出来。
   * 于是「亮壁纸」会把标题栏文字染成近黑色，而它实际坐在
   * 深灰面板（rgb(52 54 57)）上——黑字压在深灰上，对比度不到 1.5:1，
   * 品牌名和三个窗口按钮几乎看不见。
   *
   * 现在只在玻璃模式下才采样（那时壁纸真的会透上来）；
   * 实色模式直接清空，回到默认的白字。
   *
   * ⚠ 依赖放 `backgroundUrl`、`glass` 与 `toneKey`：
   * 标题栏高度固定 36px，采样带按图片自身比例算，与窗口尺寸无关，不必监听 resize；
   * 但**合成色会随滑杆变**，所以那四个参数必须进依赖（见 `toneKey` 的说明）。
   */
  useEffect(() => {
    if (visualPaused) return;
    if (!backgroundUrl || !glass) {
      setTone(null);
      return;
    }
    let cancelled = false;
    void (async () => {
      /*
       * ⚠⚠ 改走 Rust 命令，不再用 `detectTitlebarTone`。 ⚠⚠
       *
       * 那个前端实现用 `<img>` + canvas `getImageData` 读像素，
       * 而图片来自 `http://bg.localhost`、页面来源是 `tauri.localhost`
       * （生产）或 `localhost:5273`（开发）——**不同源 ⇒ canvas 被污染
       * ⇒ 抛 SecurityError**，异常被它自己的 catch 吞掉返回 null。
       * 结果就是 `tone` 永远是 null，**标题栏反色从来没生效过**，
       * 而且完全不报错：亮壁纸下白字照样是白字。
       *
       * 实测证据：壁纸顶部采样带平均相对亮度 0.4345 > 0.36，
       * 按算法应判 `on-light`（黑字），但标题栏 className 里
       * 既没有 `on-light` 也没有 `on-dark`。
       */
      // 材质与主题先更新界面，再合并写盘；采样必须等待后端配置同步。
      await useApp.getState().flushConfig();
      if (cancelled || isVisualPaused()) return;
      const next = await getTitlebarTone();
      if (!cancelled && !isVisualPaused()) setTone(next);
    })().catch((error: unknown) => {
      if (!cancelled) console.warn("[标题栏] 视觉采样失败：", error);
    });
    return () => {
      cancelled = true;
    };
  }, [backgroundUrl, glass, toneKey, visualPaused]);

  /** 窗口是否最大化。拿不到窗口（浏览器预览）时恒为 false */
  const syncMaximized = useCallback(async () => {
    if (!IN_TAURI || isVisualPaused()) return;
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      const isMax = await getCurrentWindow().isMaximized();
      if (isVisualPaused()) return;
      setMaximized(isMax);
      /*
       * 把最大化状态同步到 `<html>` 上。
       *
       * ⚠ 这不是为了本组件——按钮图标用的是上面那个 `maximized` state。
       * 这个类是给 **CSS** 用的：`.app-frame` 有 `border-radius`（无边框窗口
       * 靠它裁出圆角）与 `padding`（给背景图留一圈可见区）。
       * 最大化时窗口贴满屏幕，留着圆角会让**四角透出桌面底色**，
       * 留着留白会在屏幕四周留一圈黑边——两个都是「一眼就能看出不对」的缺陷。
       *
       * 所以 `html.is-maximized .app-frame` 把这两个都归零。
       * 归零必须发生在窗口尺寸变化**之后**，所以这里跟着 `onResized` 走，
       * 而不是只在按钮点击时算一次（用户可能双击标题栏、或用 Win+↑）。
       */
      document.documentElement.classList.toggle("is-maximized", isMax);
    } catch {
      // 拿不到就当没最大化：只会让图标停在「最大化」那一档，不影响可用性
    }
  }, []);


  useEffect(() => {
    if (!IN_TAURI) return;

    let unlistenResize: (() => void) | undefined;
    let unlistenFocus: (() => void) | undefined;
    let disposed = false;
    let resizeTimer: ReturnType<typeof setTimeout> | undefined;

    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        const win = getCurrentWindow();

        await syncMaximized();
        if (disposed) return;

        /*
         * 尺寸变化后重新判定最大化状态。
         *
         * ⚠ 这里**必须**在 `onResized` 里查一次 `isMaximized()`，而不能
         * 只看事件里的宽高：最大化时窗口尺寸等于屏幕尺寸，但「等于屏幕尺寸」
         * 也可能是用户手动拉到的（虽然 Windows 会给这种窗口一个略小的尺寸）。
         * 用 `isMaximized()` 是唯一可靠的判据。
         *
         * ⚠ 但 `onResized` 在最大化动画**过程中**会连续触发多次，而
         * `isMaximized()` 在动画结束前可能仍返回 false。所以这里做一个
         * 短延迟复查：200ms 后再查一次，确保拿到最终状态。
         * 这不是「猜」——是 Tauri/Windows 的已知时序特性：
         * `WM_SIZE` 先于 `WM_STATECHANGE` 到达。
         */
        const unResize = await win.onResized(() => {
          void syncMaximized();
          // 动画结束后复查一次；合并连续尺寸事件并在卸载时回收。
          clearTimeout(resizeTimer);
          resizeTimer = setTimeout(() => {
            if (!disposed) void syncMaximized();
          }, 200);
        });
        if (disposed) { unResize(); return; }
        unlistenResize = unResize;
        // 失焦时标题栏要变暗一档，这是桌面应用的通用语汇：
        // 用户一眼能看出「这个窗口现在收不到键盘输入」。
        const unFocus = await win.onFocusChanged(({ payload }) => {
          setFocused(payload);
          // 焦点变化时也复查一次：Win+↑ / 双击标题栏最大化不一定伴随 resize
          if (payload) void syncMaximized();
        });

        if (disposed) unFocus();
        else unlistenFocus = unFocus;
      } catch {
        // 浏览器预览：没有窗口 API，静态外观即可
      }
    })();

    return () => {
      disposed = true;
      clearTimeout(resizeTimer);
      unlistenResize?.();
      unlistenFocus?.();
    };
  }, [syncMaximized]);

  useEffect(() => {
    if (!visualPaused) void syncMaximized();
  }, [visualPaused, syncMaximized]);

  const minimize = () => {
    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        await getCurrentWindow().minimize();
      } catch {
        // 浏览器预览里点最小化没有意义，静默即可
      }
    })();
  };

  const toggleMaximize = () => {
    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        await getCurrentWindow().toggleMaximize();
        // 立刻同步一次，不等 resize 事件回来——双击标题栏时手感更快
        await syncMaximized();
      } catch {
        /* 同上 */
      }
    })();
  };

  /**
   * 关闭。
   *
   * **不能直接 `close()`**：`App.tsx` 的 `useCloseGuard` 拦的是
   * `CloseRequested`，它负责在真正关闭前把配置冲盘。这里走同一个入口，
   * 才能保证「点右上角叉号」与「点系统关闭」是同一套行为。
   *
   * `close()` 会触发 `CloseRequested`，正是我们要的。
   */
  const close = () => {
    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        await getCurrentWindow().close();
      } catch {
        // 浏览器预览：退回 `beforeunload` 那条兜底
      }
    })();
  };

  return (
    <>
      <header
        className={clsx(
          "relative flex h-9 shrink-0 items-center",
          /*
           * ── 第十三轮：标题栏回到面板内部，恢复 L 形骨架 ──
           *
           * 历史：
           * | 轮次 | 形态 | 问题 |
           * |---|---|---|
           * | 11.5 | 整条铺满 `surface-chrome` | 一条横贯全屏的深色带 |
           * | 11.10 | 只给品牌区上底色（L 形） | 在面板**外面**，右侧壁纸露到顶 |
           * | 12 | 整条全透明 + 采样壁纸明暗反色 | 顶部成了一条悬空透明带 |
           * | **13（本轮）** | **面板内部 + 品牌区 chrome 底 + 右侧透明** | — |
           *
           * 本轮的前提变了：标题栏现在在 `.app-shell` **内部**（见 App.tsx），
           * 它拿到的是主面板的底色。于是「L 形」不再需要靠对齐
           * `--sidebar-w` 的技巧来拼——品牌区给 chrome 底色，
           * 右侧保持透明露出主面板底色，两者天然属于同一块面板。
           *
           * ⚠ 右侧透明**不会**再让壁纸露到顶：主面板已经把壁纸挡住了。
           * 这就是为什么本轮可以安全地回到「L 形 + 透明右侧」，
           * 而 11.10 那版不行——那时面板在标题栏下方才开始。
           *
           * ⚠ 文字色仍然保留自适应（`on-light` / `on-dark`）：
           * 主面板在玻璃模式下是半透明的，壁纸会透上来一档，
           * 极端壁纸下仍可能需要反色。那是兜底，不再是主要机制。
           */
          "titlebar",
          tone === "on-light" && "on-light",
          tone === "on-dark" && "on-dark",
          // 失焦时整体压暗，并去掉品牌色，避免「两个窗口都在抢注意力」
          !focused && "titlebar-blurred",
        )}
        // "deep"：整条标题栏（含内部的文字、留白）都能拖动窗口，
        // 但按钮会自动阻断——见文件头第 1 条
        data-tauri-drag-region="deep"
      >
        {/* 品牌区：图标 + 名称 + 版本。
            给 chrome 底色，与下面的侧栏连成 L 形导航带。

            ⚠⚠ 宽度改成**内容优先**：`min-w-[--sidebar-w]` 而不是 `w-[--sidebar-w]`。 ⚠⚠

            原来写死等于侧栏宽度，为的是让 L 形两条臂严丝合缝。
            但窗口收到 1244 时侧栏是 176px，而这几个字的自然宽度约 180px——
            名称和版本双双被 `truncate` 咬成「MC服务器…」「v0.1…」，
            正是用户截图报的那一处。

            现在 `min-w-*` 只保证「不窄于侧栏」，内容更长时由 max-content 撑开：
            侧栏窄到 176 时品牌区约 180，多出的几像素在玻璃模式下完全看不出来
            （那时两边底色都是 transparent），实色模式下也只是右边缘错开几像素。
            相比「品牌名被省略号截断」，这点错位明显更可接受。

            ⚠ 不要再写成固定 `w-*`。写死宽度就是在赌「文字永远放得下」，
            而中文 + 版本号 + 图标这三样东西的宽度不受我们控制。 */}
        <div
          className={clsx(
            "titlebar-brand relative flex h-full shrink-0 items-center gap-2 px-3",
            "min-w-[var(--sidebar-w,200px)]",
            "adaptive-ink",
          )}
        >
          <img
            src={appIcon}
            alt=""
            aria-hidden="true"
            draggable={false}
            className="size-[18px] shrink-0"
            style={{ imageRendering: "pixelated" }}
          />
          {/*
            ⚠ 名称与版本**都不再 truncate**。

            原来两个都带 `truncate`，配合写死的 176px 宽度，结果就是
            「MC服务器…」「v0.1…」——用户以为是自己改坏了，实际是宽度不够。

            现在宽度跟着内容走（见外层 `min-w-*` 的说明），这里只需要
            `whitespace-nowrap` 保证不被折断。真要放不下时，
            整块品牌区会挤占中间的拖拽留白，而不是把字吞掉——
            拖拽区本来就是空的，牺牲它没有任何代价。
          */}
          <span className="text-meta font-semibold whitespace-nowrap">
            {t("sidebar.appName")}
          </span>
          {appInfo && (
            <span className="adaptive-ink-dim shrink-0 font-mono text-micro whitespace-nowrap">
              v{appInfo.version}
            </span>
          )}
        </div>

        {/*
         * 中间是**纯拖拽区**，没有任何装饰。
         *
         * ⚠ 这里原来放了一条 `.brand-hairline`（紫→绿的 1px 渐变线），
         * 横跨整个窗口中部。在深色底上它就是一条会发光的横线，
         * 既不属于品牌也不属于内容，纯粹是视觉噪音，已删除。
         */}
        <div className="titlebar-drag relative h-full flex-1" />

        {/*
         * 窗口控制。三个按钮各自 46×36，与 Windows 原生热区同尺寸。
         *
         * ⚠ 按钮区**不铺底色**：它下面就是主面板，颜色已经稳定，
         * 不需要 11.10 那版为「壁纸露到顶」加的横向暗晕渐变。
         * 悬停只提亮图标；关闭键保留红色——那是 Windows 用户的肌肉记忆。
         */}
        <div className="titlebar-controls relative flex h-full shrink-0 items-stretch">
          <WindowButton label={t("titlebar.minimize")} onClick={minimize}>
            {/*
             * ⚠⚠ 图标尺寸与线宽是**可读性参数**，不是装饰。 ⚠⚠
             *
             * 实测（浅色主题、标题栏底色 #EAECF2、系统缩放 100%）：
             *   `size={14} strokeWidth={1.8}` → 最暗像素只有 **125**，
             *   与底色对比度 **1.84:1** —— 细横线被抗锯齿糊成灰色，
             *   用户看到的就是「按钮跟背景融为一体」。
             *
             * ── ⚠ 关键单位陷阱：`strokeWidth` 是 **viewBox 单位（24）**，不是像素 ──
             *
             * lucide 图标的 viewBox 固定 24×24，`size` 是最终渲染边长。
             * 所以实际笔画宽度 = `strokeWidth × (size / 24)`：
             *
             * | size | strokeWidth | 实际笔画 |
             * |---|---|---|
             * | 14 | 1.8 | **1.05px** ← 旧值，难怪糊 |
             * | 16 | 2   | **1.33px** ← 还不够 |
             * | 16 | 3   | **2.00px** ← 当前值 |
             *
             * 小于 2 物理像素的笔画必然被抗锯齿摊薄成灰，无论设多深的颜色。
             * 这是**光栅化下限**，不是颜色问题——所以「调深颜色」治不好它。
             */}
            <Minus size={16} strokeWidth={3} />
          </WindowButton>

          <WindowButton
            label={
              maximized ? t("titlebar.restore") : t("titlebar.maximize")
            }
            onClick={toggleMaximize}
          >
            {maximized ? (
              // 「还原」用两个叠起来的方框，与 Windows 一致
              <span className="relative block size-[15px]">
                <span className="absolute top-0 right-0 size-[11px] rounded-[1.5px] border-2 border-current" />
                {/*
                  ⚠ 前面那个方框需要**遮住**后面那个的边角，所以要一块底色。
                  用 `.restore-back` 取与主面板相反的实色（见 CSS），
                  这样小方块始终「遮挡」而不是「叠加」。
                */}
                <span className="restore-back absolute bottom-0 left-0 size-[11px] rounded-[1.5px] border-2 border-current" />
              </span>
            ) : (
              <Square size={16} strokeWidth={3} />
            )}
          </WindowButton>

          <WindowButton label={t("titlebar.close")} onClick={close} danger>
            <X size={16} strokeWidth={3} />
          </WindowButton>
        </div>
      </header>

      {/* 边框手柄。最大化时整体不渲染——最大化窗口不该有可拉拽的边 */}
      {IN_TAURI && !maximized && <ResizeHandles />}
    </>
  );
}

/** 单个窗口控制按钮。热区 46×36，与系统标题栏一致 */
function WindowButton({
  label,
  onClick,
  danger,
  children,
}: {
  label: string;
  onClick: () => void;
  danger?: boolean;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onClick={onClick}
      className={clsx(
        "window-btn flex w-[46px] items-center justify-center",
        /*
         * ── 第二十三轮：恢复悬停底色，并给图标一层局部衬底 ──
         *
         * 上一版把悬停底色整体去掉了，只留 `opacity-80 → 100`。
         * 用户反馈「三个按钮有两个鼠标移上去跟没反应一样」——
         * 那是必然的：关闭键有红色 `hover:bg-[#e81123]`，另外两个
         * 只从 80% 提到 100%，在半透明面板上肉眼几乎分辨不出。
         *
         * 现在：三个按钮**同一套**悬停语汇（.window-btn 里定义），
         * 关闭键仍然是红色（Windows 用户的肌肉记忆）。
         *
         * ⚠ 不再用 `opacity-80` 做常态：图标本来就坐在半透明面板上，
         * 再打八折会和背景「融为一体」——这正是用户的原话。
         * 常态直接用满强度的 `currentColor`，由 `.titlebar.on-*` 给色。
         */
        danger ? "window-btn-danger" : "",
      )}
    >
      {children}
    </button>
  );
}

/**
 * 八个方向的缩放手柄。
 *
 * 手柄是**贴着窗口边缘的透明条**，指针落在上面时才调
 * `startResizeDragging`。用 `pointerdown` 而不是 `click`：
 * 缩放手势从按下的瞬间就该接管，等 click 会有一次明显的延迟。
 *
 * 全部 `position: fixed`：它们必须贴在窗口边缘，不能受任何滚动容器影响。
 * `z-index` 取 40——高于内容，低于通知条（50）与关闭拦截弹层（60）。
 */
function ResizeHandles() {
  const dirs: {
    edge: Edge;
    className: string;
    cursor: string;
    /** 手柄厚度：边是一条，角是两条边的交点，放大以便命中 */
    thickness: number;
  }[] = [
    // 四条边
    { edge: "North", className: "top-0 right-0 left-0", cursor: "ns-resize", thickness: RESIZE_EDGE },
    { edge: "South", className: "right-0 bottom-0 left-0", cursor: "ns-resize", thickness: RESIZE_EDGE },
    { edge: "West", className: "top-0 bottom-0 left-0", cursor: "ew-resize", thickness: RESIZE_EDGE },
    { edge: "East", className: "top-0 right-0 bottom-0", cursor: "ew-resize", thickness: RESIZE_EDGE },
    // 四个角，尺寸放大一点，更容易命中
    { edge: "NorthWest", className: "top-0 left-0", cursor: "nwse-resize", thickness: RESIZE_EDGE * 3 },
    { edge: "NorthEast", className: "top-0 right-0", cursor: "nesw-resize", thickness: RESIZE_EDGE * 3 },
    { edge: "SouthWest", className: "bottom-0 left-0", cursor: "nesw-resize", thickness: RESIZE_EDGE * 3 },
    { edge: "SouthEast", className: "right-0 bottom-0", cursor: "nwse-resize", thickness: RESIZE_EDGE * 3 },
  ];

  const start = (edge: Edge) => {
    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        await getCurrentWindow().startResizeDragging(edge);
      } catch {
        // 浏览器预览 / 权限缺失：缩放手柄不生效，但窗口本身照常可用
      }
    })();
  };

  return (
    <>
      {dirs.map(({ edge, className, cursor, thickness }) => {
        const horizontal = edge === "North" || edge === "South";
        const vertical = edge === "West" || edge === "East";

        // 边只在一个方向上限制厚度，另一个方向交给 left-0/right-0 之类的定位拉满；
        // 角两个方向都要限制，否则会沿整条边铺开，抢走边的命中区。
        const style: React.CSSProperties = { cursor };
        if (horizontal || !vertical) style.height = thickness;
        if (vertical || (!horizontal && !vertical)) style.width = thickness;

        return (
          <div
            key={edge}
            aria-hidden
            onPointerDown={() => start(edge)}
            style={style}
            className={clsx("fixed z-40", className)}
            data-resize-edge={edge}
          />
        );
      })}
    </>
  );
}
