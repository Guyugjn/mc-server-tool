import type { StateCreator } from "zustand";
import type { Notice } from "../lib/types";
import type { AppState } from "./app-types";
import type { NoticeState } from "./notice-state";

const NOTICE_LIMIT = 3;
const NOTICE_SUCCESS_MS = 3000;

/**
 * 推一条通知。
 *
 * 三条规则集中在这里，调用点不必各自判断：
 * 1. 超过上限就挤掉最旧的（用户刚看到的那几条保留）；
 * 2. 成功通知 3 秒自动消失，**错误不自动消失**；
 * 3. 同样的文案不重复堆叠——连续点十次「打开目录」失败，
 *    不该刷出十条一模一样的提示，那会把界面变成公告板。
 */
function pushNotice(
  set: (fn: (s: AppState) => Partial<AppState>) => void,
  input: Omit<Notice, "id">,
  id: number,
  dismiss: (id: number) => void,
) {
  set((s) => {
    // 同文案同级别已经在显示：只保留新的那条（相当于「刷新」）
    const deduped = s.notices.filter((n) => n.message !== input.message);
    const next = [...deduped, { ...input, id }];

    /*
     * 裁剪时**优先保错误**。
     *
     * 原来是纯 FIFO：连点三次「打开目录」成功（三条成功通知各 3 秒消失），
     * 期间一条「打开失败」的错误会被挤出屏幕——而错误恰恰是唯一
     * 「不自动消失、需要用户反复看」的那一档。不自动消失≠不会被挤掉。
     *
     * 规则：超限时先从 success / warning 里淘汰最旧的；
     * 只有它们都没了（全是 error）才动最旧的 error。
     */
    let trimmed = next;
    while (trimmed.length > NOTICE_LIMIT) {
      const victim = trimmed.findIndex((n) => n.level !== "error");
      trimmed = trimmed.filter((_, i) => i !== (victim === -1 ? 0 : victim));
    }
    return { notices: trimmed };
  });

  if (input.level === "success") {
    setTimeout(() => {
      dismiss(id);
    }, NOTICE_SUCCESS_MS);
  }
}

export function createNoticeActions(nextId: () => number): StateCreator<AppState, [], [], NoticeState> {
  return (set, get) => {
    const post = (input: Omit<Notice, "id">) => pushNotice(set, input, nextId(), (id) => get().dismissNotice(id));
    return {
      notices: [],
      notify: {
        // 三个级别只在「是否自动消失」与配色上不同。
        // 错误不自动消失是刻意的：用户需要一个能反复看的原因，
        // 尤其是「打开文件夹失败」「复制失败」这种要照做的提示。
        success: (message, action) =>
          post({ level: "success", message, action }),
        warning: (message, action) =>
          post({ level: "warning", message, action }),
        error: (message, action) =>
          post({ level: "error", message, action }),
      },
      dismissNotice: (id) =>
        set((s) => ({ notices: s.notices.filter((n) => n.id !== id) })),

      taskWarnings: [],
      taskWarningSeen: [],
      taskWarningDetails: {},
      warnTask: (key, kind, detail, outcome = "failed") => set((s) => {
        const previous = s.taskWarningDetails[key];
        if (previous === detail) return {};
        const existing = s.taskWarnings.find((warning) => warning.key === key);
        const updated = existing
          ? s.taskWarnings.map((warning) => warning.key === key ? { ...warning, detail, outcome } : warning)
          : [...s.taskWarnings, { key, kind, detail, outcome }];
        return {
          taskWarningSeen: s.taskWarningSeen.includes(key) ? s.taskWarningSeen : [...s.taskWarningSeen, key],
          taskWarningDetails: { ...s.taskWarningDetails, [key]: detail },
          taskWarnings: updated,
        };
      }),
      acknowledgeTaskWarning: () => set((s) => ({ taskWarnings: s.taskWarnings.slice(1) })),
    };
  };
}
