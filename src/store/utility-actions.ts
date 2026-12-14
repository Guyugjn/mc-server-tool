import type { StateCreator } from "zustand";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { t } from "../i18n";
import type { AppState } from "./app-types";
import { emptySummary, recountAll } from "./store-helpers";

type UtilityActions = Pick<AppState, "openPathSafe" | "revealPath" | "copyFileName" | "copyText" | "copySummary" | "runSelfCheck">;

/** 打开与定位文件、复制内容及环境自检。 */
export const createUtilityActions: StateCreator<AppState, [], [], UtilityActions> = (set, get) => ({
  /**
   * 用系统默认方式打开一个路径。
   *
   * 文档 P1「用户操作失败被静默吞掉」的收口点：调用点不再写
   * `void openPath(x).catch(() => {})`，而是走这里，失败必有原因。
   *
   * 返回是否成功。调用方要据此决定界面状态（比如按钮变「已打开」）——
   * 「函数返回了」不等于「成功了」，那正是「点了一下什么也没发生、
   * 程序还说成功了」的来源。
   */
  async openPathSafe(path, successMessage) {
    try {
      await api.openPath(path);
      if (successMessage) get().notify.success(successMessage);
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.openFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  /** 在资源管理器里定位一个文件。返回是否成功 */
  async revealPath(path) {
    try {
      await api.revealInExplorer(path);
      get().notify.success(t("notice.revealed"));
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.revealFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  /**
   * 复制文件名。
   *
   * 高频动作，成功也要给反馈——文档 P2 明确写了「复制文件名成功：无任何提示，
   * 用户会怀疑没复制上」。
   *
   * 返回是否成功：调用方要用它决定按钮要不要变「已复制」。
   * 如果只返回 `void`，失败时会出现「红色错误通知 + 按钮显示已复制」
   * 的矛盾画面——按钮在撒谎。
   */
  async copyFileName(name) {
    try {
      await api.copyToClipboard(name);
      get().notify.success(t("notice.copiedFileName"));
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.copyFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  /** 复制任意文本。返回是否成功 */
  async copyText(text) {
    try {
      await api.copyToClipboard(text);
      // ⚠ 文案要区分：`copyFileName` 复制的是一个文件名，
      // 这里复制的可能是整段日志或摘要。复用「已复制文件名」会让
      // 用户以为只复制到了名字。
      get().notify.success(t("notice.copiedText"));
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.copyFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  /**
   * 复制一段可直接粘贴的 Markdown 摘要。
   *
   * 格式由后端 `report::build_markdown` 生成，前端不重写——
   * 两处格式必然漂移，而用户会同时看到导出的文件与复制到的文本。
   *
   * 返回是否成功。没有可复制的数据时返回 false 且**不弹通知**：
   * 那不是失败，只是还没扫描过。
   */
  async copySummary() {
    const { result, live } = get();
    const profiles = result?.profiles ?? live.filter(Boolean);
    if (profiles.length === 0) return false;

    try {
      const summary = result?.summary ?? recountAll(profiles, emptySummary());
      const md = await api.buildSummaryMarkdown(profiles, summary);
      await api.copyToClipboard(md);
      get().notify.success(t("notice.summaryCopied"));
      return true;
    } catch (e) {
      get().notify.error(
        t("notice.copyFailed", { detail: formatUserError(e) }),
      );
      return false;
    }
  },

  async runSelfCheck() {
    try {
      const report = await api.runSelfCheck();
      set({ selfCheck: report });
    } catch (e) {
      const detail = formatUserError(e);
      set({ configError: detail });
      get().notify.error(t("error.loadFailed", { detail }));
    }
  },
});
