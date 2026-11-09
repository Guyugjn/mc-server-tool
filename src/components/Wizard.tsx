/**
 * 首次启动引导。
 *
 * 三步：选目录 → 扫描 → 看结果。加上环境自检。
 *
 * 设计上不强制用户看完才能用——右上角随时能关。
 * 引导的价值是让第一次打开的人知道该干什么，
 * 不是拦住他。完成状态会记住，之后不再自动弹出。
 */

import { useState } from "react";
import {
  ArrowRight,
  CheckCircle2,
  FolderOpen,
  ListFilter,
  ScanLine,
  Sparkles,
  X,
  XCircle,
} from "lucide-react";
import clsx from "clsx";
import { motion, useReducedMotion } from "motion/react";
import { open } from "@tauri-apps/plugin-dialog";
import { Button, Callout, ProgressBar } from "./ui";
import { useApp } from "../store/app";
import { IN_TAURI } from "../lib/bridge";
import { checkPath } from "../lib/path-check";
import { t } from "../i18n";
import { 时长, 缓动 } from "../lib/motion";

const STEPS = [
  {
    icon: FolderOpen,
    title: t("wizard.step1.title"),
    desc: t("wizard.step1.desc"),
  },
  {
    icon: ScanLine,
    title: t("wizard.step2.title"),
    desc: t("wizard.step2.desc"),
  },
  {
    icon: ListFilter,
    title: t("wizard.step3.title"),
    desc: t("wizard.step3.desc"),
  },
];

export function Wizard() {
  const dismiss = useApp((s) => s.dismissWizard);
  const setSelectedDir = useApp((s) => s.setSelectedDir);
  const selfCheck = useApp((s) => s.selfCheck);
  const runSelfCheck = useApp((s) => s.runSelfCheck);
  const reduce = useReducedMotion();

  const [checked, setChecked] = useState(false);
  const [checking, setChecking] = useState(false);

  async function doCheck() {
    setChecking(true);
    await runSelfCheck();
    setChecking(false);
    setChecked(true);
  }

  const failing = selfCheck?.items.filter((i) => !i.ok) ?? [];

  return (
    <motion.div
      className="absolute inset-0 z-50 flex items-center justify-center bg-canvas/85 p-6 backdrop-blur-sm"
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: reduce ? 0 : 时长.base, ease: 缓动.标准 }}
    >
      <motion.div
        className="surface-card w-full max-w-[540px] overflow-hidden rounded-[var(--radius-panel)] shadow-2xl"
        /*
         * 与其它模态同一套进出场（0.96 → 1 缩放 + 淡入）。
         * ⚠ 原来挂的是 `.anim-pop`（CSS `scale-in`）：只有进入、没有退出，
         * 且进入动画跑完后不留任何样式——关闭时面板直接消失。
         */
        initial={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.96 }}
        animate={reduce ? { opacity: 1 } : { opacity: 1, scale: 1 }}
        exit={reduce ? { opacity: 0 } : { opacity: 0, scale: 0.98 }}
        transition={{ duration: reduce ? 0 : 时长.base, ease: 缓动.进入 }}
      >
        {/* 头部 */}
        <div className="relative px-6 pt-6 pb-5">
          <button
            onClick={() => void dismiss()}
            className="absolute top-4 right-4 rounded-[var(--radius-control)] p-1 text-ink-faint transition-colors hover:bg-faint hover:text-ink"
            aria-label={t("wizard.skip")}
          >
            <X size={14} />
          </button>

          <div className="flex items-center gap-2.5">
            <div className="brand-mark flex size-9 items-center justify-center rounded-[10px] text-white">
              <Sparkles size={20} strokeWidth={2.2} />
            </div>
            <div>
              <h1 className="text-title font-semibold text-ink">{t("wizard.title")}</h1>
              <p className="text-meta text-ink-muted">
                {t("wizard.subtitle")}
              </p>
            </div>
          </div>
        </div>

        {/* 步骤：编号圆点 + 竖线连成一条路径，与「生成服务端」页同一套语言 */}
        <div className="space-y-1 px-6 pb-4">
          {STEPS.map((s, i) => {
            const Icon = s.icon;
            return (
              <div key={s.title} className="flex gap-3 py-2.5">
                <div className="relative flex shrink-0 flex-col items-center">
                  <div className="flex size-7 items-center justify-center rounded-full bg-brand-soft text-brand">
                    <Icon size={14} />
                  </div>
                  {i < STEPS.length - 1 && (
                    <div className="mt-1 w-px flex-1 bg-hairline-strong" />
                  )}
                </div>
                <div className="min-w-0 pt-0.5">
                  <p className="text-body font-medium text-ink">{s.title}</p>
                  <p className="mt-0.5 text-meta leading-relaxed text-ink-muted">
                    {s.desc}
                  </p>
                </div>
              </div>
            );
          })}
        </div>

        {/* 环境自检 */}
        <div className="border-t border-hairline px-6 py-4">
          {!checked && !checking && (
            <div className="flex items-center justify-between gap-3">
              <p className="text-meta text-ink-muted">
                {t("wizard.checkPrompt")}
              </p>
              <Button size="sm" onClick={doCheck}>
                {t("wizard.checkButton")}
              </Button>
            </div>
          )}

          {checking && (
            <div className="space-y-1.5">
              <ProgressBar value={60} active />
              <p className="text-meta text-ink-muted">{t("wizard.checking")}</p>
            </div>
          )}

          {checked && selfCheck && (
            <div className="space-y-1.5">
              {selfCheck.items.map((item) => (
                <div key={item.id} className="flex items-start gap-2">
                  {item.ok ? (
                    <CheckCircle2 size={12} className="mt-0.5 shrink-0 text-keep" />
                  ) : (
                    <XCircle size={12} className="mt-0.5 shrink-0 text-danger" />
                  )}
                  <span
                    className={clsx(
                      "text-meta leading-relaxed",
                      item.ok ? "text-ink-muted" : "text-danger",
                    )}
                  >
                    {item.label}
                    {!item.ok && item.detail && `：${item.detail}`}
                  </span>
                </div>
              ))}

              {failing.length > 0 && (
                <Callout tone="warning" className="mt-2">
                  {t("wizard.checkFailed", { count: failing.length })}
                </Callout>
              )}
            </div>
          )}
        </div>

        {/* 底部按钮 */}
        <div className="flex items-center gap-2 border-t border-hairline bg-faint px-6 py-3.5">
          <Button size="sm" variant="ghost" onClick={() => void dismiss()}>
            {t("wizard.later")}
          </Button>
          <div className="flex-1" />
          <Button
            variant="primary"
            trailing={<ArrowRight size={12} />}
            disabled={!IN_TAURI}
            onClick={async () => {
              const picked = await open({ directory: true, multiple: false });
              if (typeof picked === "string") {
                if (!await checkPath(picked, "mods", { scope: "mods-choice" })) return;
                setSelectedDir(picked);
              }
              await dismiss();
            }}
          >
            {t("wizard.start")}
          </Button>
        </div>
      </motion.div>
    </motion.div>
  );
}

/** 供外部复用 */
