/**
 * 设置页。
 *
 * ── 这一版的结构：单层导航 ──
 *
 * 分区导航全部交给**左侧栏**（见 `components/Sidebar.tsx` 的 `SettingsNav`），
 * 顶部标签栏与页内分组头**都去掉了**。纵向空间全部留给表单控件。
 *
 * 原先有两层导航叠在一起：
 *   第一层：TopBar 里的七个标签（数据源 / 扫描 / 改判 / 规则 / 服务端 / 路径 / 外观）
 *   第二层：本文件里的分组头（「扫描」+ 一句说明）
 *
 * 两层说的是同一件事——「你在哪一页」——而第二层还占掉 40 多像素
 * （分组名 11px 行 + 说明 12px 行 + 下边框 + 上下内距）。
 * 在 680px 最小高度下，设置页首屏只剩不到三行控件。
 *
 * ⚠ 分组语义没有丢：它搬到了侧栏的分组标题上
 * （扫描 / 生成服务端 / 界面），而且搜索框还能过滤。
 * 这里只负责渲染当前分区的内容。
 *
 */

import { useApp, type SettingsTab } from "../store/app";
import { cn } from "../lib/cn";
import { lazy, Suspense, useState, type ComponentType } from "react";
import { t } from "../i18n";

const AboutClassification = lazy(() => import("./About").then((module) => ({ default: module.About })));
const SourcesSettings = lazy(() => import("./settings/Sources").then((module) => ({ default: module.SourcesSettings })));
const ScanSettings = lazy(() => import("./settings/Scan").then((module) => ({ default: module.ScanSettings })));
const OverridesSettings = lazy(() => import("./settings/Overrides").then((module) => ({ default: module.OverridesSettings })));
const ProgramAbout = lazy(() => import("./settings/ProgramAbout").then((module) => ({ default: module.ProgramAbout })));
const PathsSettings = lazy(() => import("./settings/Paths").then((module) => ({ default: module.PathsSettings })));
const AppearanceSettings = lazy(() => import("./settings/Appearance").then((module) => ({ default: module.AppearanceSettings })));

const PANELS = {
  sources: SourcesSettings,
  scan: ScanSettings,
  overrides: OverridesSettings,
  about: ProgramAbout,
  paths: PathsSettings,
  appearance: AppearanceSettings,
} satisfies Record<SettingsTab, ComponentType>;

export function Settings() {
  const tab = useApp((s) => s.settingsTab);
  const Panel = PANELS[tab] ?? SourcesSettings;

  /*
   * ── ⚠⚠ 第十九轮修正：右侧那一大片空白的真因是 `max-w-2xl` 没居中 ──
   *
   * 原来写的是 `max-w-2xl`（672px）——限宽本身是对的，设置项是
   * 「标签 + 控件」的短行，拉满 1100px 会让标签和开关隔着一整屏。
   * 但它**没有 `mx-auto`**，于是：
   *   内容区宽 848px → 内容只占左边 672px → 右侧空出 176px 死白。
   * 限宽的效果变成了「左边挤着、右边空着」，而不是「居中的一列」。
   *
   * 现在：`mx-auto` + 上限放到 `max-w-3xl`（768px）。
   * 672 对「一行一个控件」来说偏窄——`Sources` 的说明文字与
   * `Scan` 的滑块刻度都被压得偏挤；768 在 848px 的内容区里
   * 两侧各留 40px，既居中又不再有大片死白。
   *
   * ⚠ 外观页不受限宽（`wide`）：它有背景预览与两张风格卡，
   * 需要把宽度用满。这一条保持原样。
   */
  const wide = tab === "appearance";

  return (
    /*
     * ⚠ 外层不加任何视觉容器。
     * 原来是 `overflow-auto px-5 py-4` 再套一个 `mx-auto max-w-*` 的 div——
     * 两层 padding 叠在一起，窗口窄时内容左右各被吃掉 40px。
     * 现在只有一层 `.page-pad`。
     *
     * ⚠ 页与页之间的切换动画由 `App.tsx` 的 `<ViewFade>` 负责
     * （它按 `module:settingsTab` 变化重挂载，用 motion 做进出场）。
     * **这里不要再自己挂动画类。**
     *
     * 历史：这里曾经挂过 `.view-fade`，而那个类的初始 `opacity` 是 0，
     * 要靠 `is-in` 推到 1。少了对应的 rAF 逻辑，结果是整个设置模块
     * **永久透明**——用户点「设置」只看到一片空白。
     * 现在那条 CSS 规则已经被彻底删除，进来只会「没有动画」，不会变透明。
     */
    <div className="min-h-0 flex-1 overflow-auto">
      <div className={cn("page-pad pb-10", !wide && "mx-auto max-w-3xl")}>
        {/* key 让切换分区时重新挂载子面板，页内状态（展开/输入）随之复位 */}
        <div key={tab}>
          {tab === "scan" && <ClassificationHelp />}
          <Suspense fallback={<div role="status">{t("common.loading")}</div>}><Panel /></Suspense>
        </div>
      </div>
    </div>
  );
}

function ClassificationHelp() {
  const [expanded, setExpanded] = useState(false);
  return (
    <details className="mb-2 border-b border-hairline" onToggle={(event) => setExpanded(event.currentTarget.open)}>
      <summary className="cursor-pointer py-2 text-body font-medium">{t("classify.tab.about")}</summary>
      {expanded && <Suspense fallback={<div role="status">{t("common.loading")}</div>}><AboutClassification /></Suspense>}
    </details>
  );
}
