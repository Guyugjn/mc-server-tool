import type { StateCreator } from "zustand";
import type { ModProfile, ScanStage } from "../lib/types";
import { idleTask } from "../lib/types";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { t } from "../i18n";
import { normalizeDirPath } from "../lib/paths";
import { createScanRowBatch } from "../lib/scan-row-batch";
import { createScanProgress } from "../lib/scan-progress";
import { createScanProgressBatch } from "../lib/scan-progress-batch";
import type { AppState } from "./app-types";
import { flushConfigSave, pendingSaveState } from "./config-persistence";
import type { ScanState } from "./scan-state";
import { runtime } from "./store-session";
import { automaticBaselines, taskCancelled, taskFailed, taskSuccess } from "./store-helpers";

type ScanActions = Pick<ScanState,
  "setSelectedDir" | "runScan" | "recheckPending" | "cancel" | "dispatchScanCancel" | "clearResult">;

/** 扫描、局部重扫与取消。 */
export const createScanActions: StateCreator<AppState, [], [], ScanActions> = (set, get) => {
  /** 两种扫描共用订阅、轮次隔离、早到取消与收尾，结果发布由调用方决定。 */
  function createScanSession(token: number, recheck: boolean, onRows?: (rows: ReadonlyMap<number, ModProfile>) => void, onDispose?: () => void) {
    let progress: ReturnType<typeof createScanProgress>;
    let run = 0;
    const previousRun = get().scanEventRunId;
    const readRows = new Map<number, boolean>();
    let pending = 0;
    let closed = false;
    const listeners = new Set<() => void>();
    const current = () => !closed && token === runtime.scan.scanToken;
    const accepts = (runId: number) => {
      if (runtime.scan.scanStarting || !current() || runId <= previousRun || (run !== 0 && runId !== run)) return false;
      if (run === 0) {
        run = runId;
        set({ scanEventRunId: runId });
      }
      return true;
    };
    const ready = () => {
      runtime.scan.scanReady = true;
      if (get().scanTask.status === "cancelling") void get().dispatchScanCancel();
    };
    const progressBatch = createScanProgressBatch<{
      stage: ScanStage;
      next: NonNullable<ReturnType<ReturnType<typeof createScanProgress>["update"]>>;
      text: string;
    }>((item) => {
      if (item.stage.kind === "copying-output" && (get().scanTask.status === "cancelling" || runtime.scan.scanCancelSent)) {
        get().warnTask(`scan-late-${token}`, "scan", t("task.warning.cancelTooLate"), "cancelFailed");
      }
      set((s) => {
        const cancelling = s.scanTask.status === "cancelling" && item.stage.kind !== "copying-output";
        return {
          stage: item.next.description,
          progressText: item.text,
          progressPercent: item.next.percent,
          scanRead: item.next.read,
          scanEta: item.next.eta,
          scanTask: {
            ...s.scanTask,
            status: cancelling ? "cancelling" : "running",
            stage: cancelling ? t("task.cancelling") : item.text,
            percent: item.next.percent,
            done: item.next.done,
            total: item.next.total,
          },
        };
      });
    });
    const dispose = () => {
      if (closed) return;
      closed = true;
      onDispose?.();
      progressBatch.dispose();
      for (const unlisten of listeners) unlisten();
      listeners.clear();
      if (runtime.scan.disposeScanEvents === dispose) runtime.scan.disposeScanEvents = null;
    };
    const register = async (subscription: Promise<() => void>) => {
      const unlisten = await subscription;
      if (!current()) unlisten();
      else listeners.add(unlisten);
    };
    runtime.scan.disposeScanEvents?.();
    runtime.scan.disposeScanEvents = dispose;
    return {
      current,
      dispose,
      finish(runId: number) {
        dispose();
        set((s) => ({ scanEventRunId: Math.max(s.scanEventRunId, runId) }));
        return progress;
      },
      close() {
        if (token === runtime.scan.scanToken) runtime.scan.scanStarting = false;
        dispose();
      },
      async subscribe() {
        // 后端从持久配置读取来源和扫描设置；刚调整后立即扫描时，先等待防抖写入完成。
        if (pendingSaveState().hasPending) {
          await flushConfigSave();
        }
        if (!current()) return false;
        if (runtime.config.lastConfigSaveError) throw new Error(t("error.saveFailed", { detail: runtime.config.lastConfigSaveError }));
        const mayGoOnline = get().config?.sources?.some((source) => source.enabled && source.id !== "builtin-client-list") ?? true;
        progress = createScanProgress(mayGoOnline, recheck && mayGoOnline);
        await register(api.onScanProgress((p) => {
          if (!accepts(p.run_id)) return;
          if (p.stage.kind === "copying-output") runtime.scan.scanReady = true;
          else ready();
          const next = progress.update(p.stage, performance.now());
          if (!next) return;
          progressBatch.push({ stage: p.stage, next, text: api.describeStage(next.description) });
        }));
        if (!current()) return false;
        await register(api.onScanRows((batch) => {
          const updates = new Map<number, ModProfile>();
          for (const p of batch) {
            if (!Number.isSafeInteger(p.index) || p.index < 0 || p.index >= p.total || !accepts(p.run_id)) continue;
            const unresolved = p.profile.verdict.requirement === "unresolved";
            const previous = readRows.get(p.index);
            if (previous !== unresolved) {
              pending += Number(unresolved) - Number(previous === true);
              readRows.set(p.index, unresolved);
            }
            updates.set(p.index, p.profile);
          }
          if (updates.size === 0 || !current()) return;
          ready();
          if (get().scanPending !== pending) set({ scanPending: pending });
          if (current()) onRows?.(updates);
        }));
        if (!current()) return false;
        if (get().scanTask.status === "cancelling") {
          get().warnTask(`scan-${token}`, "scan", t("task.warning.cancelled"), "cancelled");
          set({ scanning: false, scanTask: taskCancelled(0, 0, t("task.warning.cancelled")) });
          return false;
        }
        runtime.scan.scanStarting = false;
        return true;
      },
      fail(error: unknown) {
        if (token !== runtime.scan.scanToken) return;
        const detail = formatUserError(error);
        get().warnTask(`scan-${token}`, "scan", detail);
        set((s) => ({
          scanning: false,
          scanError: detail,
          progressText: "",
          progressPercent: null,
          scanEta: null,
          scanTask: taskFailed(t("task.scanTitle"), detail, {
            retryable: true, done: s.scanRead, total: progress?.fileCount ?? 0,
          }),
        }));
    },
  };
}

  return {
  setSelectedDir: (selectedDir) => {
    if (get().scanning) {
      get().notify.warning(t("task.warning.scanBusy"));
      return;
    }
    const prev = get().selectedDir;

    /*
     * 同一路径不触发清空。
     *
     * 用户可能只是想再确认一次路径、或从拖放/浏览两条路选到同一个目录；
     * 每选一次就把结果清掉，等于「点一下就丢一次扫描成果」。
     * 归一化尾部分隔符再比：`D:\a\mods` 与 `D:\a\mods\` 是同一个目录。
     */
    if (normalizeDirPath(prev) === normalizeDirPath(selectedDir)) {
      set({ selectedDir });
      return;
    }

    /*
     * 换目录：把与**那一次扫描**绑定的状态一起清掉。
     *
     * 不清的后果是「新目录 + 旧结果」同时在场，而两者在界面上长得一样：
     * 统计卡、表格、完成提示、导出、落地预览全都还是上一个目录的。
     * 用户没有别的线索能分辨，只能靠记忆——这比「结果被清掉」更危险，
     * 因为他可能据此导出一份错的报告。
     *
     * ⚠⚠ **必须同时让在途的那一轮作废。** ⚠⚠
     *
     * 只清状态是不够的：`runScan` 里的 `isCurrent` 靠 `scanToken` 判断，
     * 不清 token 的话，旧目录那一轮仍在跑，进度事件继续往 `live` 里写，
     * `startScan` 返回时 `myToken === scanToken` 依然成立，于是
     * **旧目录的完整结果被写进新目录的界面**。用户看到顶栏是新路径、
     * 表格是旧数据，几分钟后点「开始分类」才发现扫的是新的。
     *
     * 顶栏的选目录按钮在扫描中是禁用的，但**拖放入口没有禁用**——
     * 这是唯一可达的路径，也是这条缺陷真实存在的原因。
     */
    runtime.scan.scanToken += 1;
    runtime.scan.disposeScanEvents?.();
    runtime.scan.disposeScanEvents = null;

    set({
      selectedDir,
      ...(get().module === "classify" && (get().classifyTab === "results" || get().classifyTab === "pick")
        ? { classifyTab: "flow" as const }
        : {}),
      result: null,
      live: [],
      baselineProfiles: [],
      restored: false,
      inspectingId: null,
      scanError: null,
      // 在途的那一轮已经作废：界面不能继续显示「正在扫描」，
      // 否则它会永远停在那个状态（token 变了，没人再把它设回 false）
      scanning: false,
      // 任务条也复位：上一轮的失败/取消提示属于旧目录
      scanTask: idleTask(),
      progressText: "",
      progressPercent: null,
      scanRead: 0,
      scanPending: null,
      scanEta: null,
      stage: null,
    });
  },

  /**
   * 本地扫描轮次 token。
   *
   * 文档 P1「扫描事件存在轮次隔离风险」的修法之一。
   *
   * 为什么光靠后端 `run_id` 不够：前端在调 `startScan` **之前**就要建监听，
   * 而 `run_id` 要等 `startScan` 返回才拿得到。这中间有一段时间窗
   * （枚举 jar + 首批元数据），上一轮的尾部事件可能在这时到达并被当成
   * 新一轮的数据。取消后立刻重扫正是这个场景。
   *
   * 本地 token 在**发起新一轮的瞬间**递增，监听器闭包捕获的是发起时的值；
   * 收到事件时若 token 已经变了，直接丢弃——这样连「还不知道 run_id」的
   * 那段时间也被覆盖住了。
   */
  async runScan({ autoOutput = false } = {}) {
    if (get().importBusy) { get().notify.warning(t("packImport.locked")); return; }
    const { selectedDir, config } = get();
    if (!selectedDir || !config || get().scanning || get().clearingResult) return;

    const myToken = ++runtime.scan.scanToken;
    runtime.scan.scanStarting = true;
    runtime.scan.scanReady = false;
    runtime.scan.scanCancelSent = false;

    // 日志先本地清空（同步），订阅与补拉放到后台。
    //
    // 不能 await 在扫描之前：日志是辅助功能，它的网络/事件订阅延迟
    // 不该推迟扫描启动，否则「点了开始要等一下才动」。
    // 补拉一次全量兜住「事件在订阅完成前就发出」的窗口。
    void get().resetClassifyLog().catch((error: unknown) => {
      if (myToken !== runtime.scan.scanToken) return;
      get().notify.warning(t("error.withNextStep", { detail: formatUserError(error) }));
    });

    set({
      scanning: true,
      scanError: null,
      stage: null,
      progressText: t("classify.preparing"),
      progressPercent: null,
      scanRead: 0,
      scanPending: null,
      scanEta: null,
      live: [],
      result: null,
      baselineProfiles: [],
      restored: false,
      inspectingId: null,
      scanTask: {
        status: "running",
        stage: t("classify.preparing"),
        percent: null,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: 0,
      },
    });

    const rows = createScanRowBatch<ModProfile>((updates) => {
      if (myToken !== runtime.scan.scanToken) return;
      set((s) => {
        const live = s.live.slice();
        for (const [index, profile] of updates) {
          // 人工判定优先；事件的新元数据仍更新，重复事件也不能反盖人工证据。
          const current = s.live[index];
          live[index] = current?.id === profile.id && current.overridden
            ? { ...profile, overridden: true, verdict: current.verdict }
            : profile;
        }
        return { live };
      });
    });
    const session = createScanSession(myToken, config.recheck.enabled, (updates) => rows.pushBatch(updates), () => rows.dispose());

    try {
      if (!await session.subscribe()) return;
      const result = await api.startScan({
        directory: selectedDir,
        recheck: config.recheck.enabled,
        ...(autoOutput ? { auto_output: true } : {}),
      });

      // token 已经变了说明用户在等待期间又发起了新一轮或清空了结果，
      // 这一轮的结果就不要再写进界面了（否则会把新一轮的数据覆盖掉）。
      if (myToken !== runtime.scan.scanToken) return;

      // 用后端给的真实 run_id 校准，之后只认这一轮的事件
      const progress = session.finish(result.run_id);
      const summary = result.summary;
      const read = result.processed ?? summary.total;
      if (!result.cancelled && get().scanTask.status === "cancelling") get().warnTask(`scan-late-${myToken}`, "scan", t("task.warning.cancelTooLate"), "cancelFailed");
      if (result.cancelled) get().warnTask(`scan-${myToken}`, "scan", t("task.warning.cancelled"), "cancelled");
      set({
        result,
        live: result.profiles,
        // 扫描返回值可能已套用手动改判，只有真实自动裁决可作为还原基线。
        baselineProfiles: automaticBaselines(result.profiles),
        scanning: false,
        progressPercent: result.cancelled ? null : 100,
        scanRead: read,
        scanPending: summary.unresolved,
        scanEta: null,
        progressText: result.cancelled
          ? t("classify.stopped", { count: summary.total })
          : t("classify.done", { count: summary.total }),
        scanTask: result.cancelled
          ? taskCancelled(read, progress.fileCount ?? read, t("task.cancelled", { count: read }))
          : taskSuccess(
              summary.total,
              summary.total,
              t("classify.done", { count: summary.total }),
            ),
      });

      for (const warning of result.warnings ?? []) get().notify.warning(warning);

      await get().refreshClassifyLog(result.run_id).catch((e: unknown) => {
        if (myToken === runtime.scan.scanToken) get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      });
    } catch (e) {
      if (myToken !== runtime.scan.scanToken) return;
      // 没有最终快照时保留已收到的行，包括不足一批的尾部。
      rows.flush();
      session.dispose();
      session.fail(e);
    } finally {
      session.close();
    }
  },

  /**
   * 只重扫上次结果里仍是「待确认」的那些。
   *
   * 交给后端自己按「上次结果 + 目录一致性」筛选（文档 20.6 已定口径：
   * 前端只传目录）。前端只做两件事：拿到新结果后合并进界面。
   */
  async recheckPending() {
    if (get().importBusy) { get().notify.warning(t("packImport.locked")); return; }
    const { selectedDir, config, result } = get();
    if (!selectedDir || !config || get().scanning || get().clearingResult) return;

    const pendingCount =
      result?.profiles.filter((p) => p.verdict.requirement === "unresolved").length ?? 0;
    if (pendingCount === 0) {
      get().notify.warning(t("results.recheckPendingEmpty"));
      return;
    }

    const myToken = ++runtime.scan.scanToken;
    runtime.scan.scanStarting = true;
    runtime.scan.scanReady = false;
    runtime.scan.scanCancelSent = false;
    void get().resetClassifyLog().catch((error: unknown) => {
      if (myToken !== runtime.scan.scanToken) return;
      get().notify.warning(t("error.withNextStep", { detail: formatUserError(error) }));
    });

    set({
      scanning: true,
      scanError: null,
      stage: null,
      progressText: t("classify.preparing"),
      progressPercent: null,
      scanRead: 0,
      scanPending: null,
      scanEta: null,
      inspectingId: null,
      scanTask: {
        status: "running",
        stage: t("classify.preparing"),
        percent: null,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: 0,
      },
    });

    // 局部重扫只观察进度；完成时由后端一次性返回重算后的完整结果。
    const session = createScanSession(myToken, false);
    try {
      if (!await session.subscribe()) return;
      const fresh = await api.startScan({
        directory: selectedDir,
        recheck: false,
        only_unresolved: true,
      });

      if (myToken !== runtime.scan.scanToken) return;
      const progress = session.finish(fresh.run_id);
      const read = fresh.processed ?? (fresh.partial && !fresh.cancelled ? progress.read : fresh.profiles.length);
      if (!fresh.cancelled && get().scanTask.status === "cancelling") get().warnTask(`scan-late-${myToken}`, "scan", t("task.warning.cancelTooLate"), "cancelFailed");
      if (fresh.cancelled) get().warnTask(`scan-${myToken}`, "scan", t("task.warning.cancelled"), "cancelled");

      const progressText = fresh.cancelled
        ? t("classify.stopped", { count: read })
        : t("classify.done", { count: read });
      set(() => {
        if (fresh.cancelled) {
          return { scanning: false, progressPercent: null, progressText, scanRead: read, scanEta: null,
            scanTask: taskCancelled(read, progress.fileCount ?? read, progressText) };
        }
        return { result: fresh, live: fresh.profiles, baselineProfiles: automaticBaselines(fresh.profiles),
          scanning: false, progressPercent: 100, progressText, scanRead: read, scanPending: fresh.summary.unresolved, scanEta: null,
          scanTask: taskSuccess(read, read, progressText) };
      });

      for (const warning of fresh.warnings ?? []) get().notify.warning(warning);
      if (!fresh.cancelled) get().notify.success(progressText);
      await get().refreshClassifyLog(fresh.run_id).catch((e: unknown) => {
        if (myToken === runtime.scan.scanToken) get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      });
    } catch (e) {
      session.fail(e);
    } finally {
      session.close();
    }
  },

  async cancel() {
    if (!get().scanning || get().scanTask.status !== "running" || get().stage?.kind === "copying-output") return;
    runtime.scan.scanCancelSent = false;
    // 先把状态切到「取消中」再发命令：按钮要立刻变成不可点的
    //「正在停止…」，否则用户会连点，而每一次点击都是一次 IPC。
    set((s) => ({
      progressText: t("classify.stopping"),
      scanTask:
        s.scanTask.status === "running"
          ? { ...s.scanTask, status: "cancelling", stage: t("task.cancelling") }
          : s.scanTask,
    }));

    if (!runtime.scan.scanStarting && runtime.scan.scanReady) await get().dispatchScanCancel();
  },

  async dispatchScanCancel() {
    if (runtime.scan.scanCancelSent || !get().scanning || get().scanTask.status !== "cancelling") return;
    runtime.scan.scanCancelSent = true;
    const token = runtime.scan.scanToken;
    try {
      const accepted = await api.cancelScan();
      if (accepted === false && token === runtime.scan.scanToken && get().scanning && get().stage?.kind === "finalizing") {
        set((s) => {
          if (s.scanTask.status !== "cancelling" || !s.stage) return s;
          const text = api.describeStage(s.stage);
          return { progressText: text, scanTask: { ...s.scanTask, status: "running", stage: text } };
        });
      }
    } catch (e) {
      if (token !== runtime.scan.scanToken || !get().scanning || get().stage?.kind === "copying-output") return;
      runtime.scan.scanCancelSent = false;
      get().warnTask(`scan-cancel-${++runtime.cancelWarningSequence}`, "scan", formatUserError(e), "cancelFailed");
      // 取消失败要告诉用户，但不能把界面卡在「取消中」——
      // 后端可能已经停了，也可能还在跑，让扫描自然结束最稳。
      get().notify.warning(t("error.withNextStep", { detail: formatUserError(e) }));
      if (token !== runtime.scan.scanToken || !get().scanning) return;
      set((s) => {
        // `stage` 仍保留最近一次接受的扫描事件；取消文案只覆盖任务标题。
        const text = s.stage ? api.describeStage(s.stage) : t("classify.preparing");
        return {
          progressText: text,
          scanTask: s.scanTask.status === "cancelling"
            ? { ...s.scanTask, status: "running", stage: text }
            : s.scanTask,
        };
      });
    }
  },

  /**
   * 清空结果。
   *
   * 文档 P2「清空结果的失败没有反馈」：原来同步清界面、后端失败被忽略，
   * 用户看到清空了但重启后结果又回来。现在**先清后端，成功了再清界面**。
   */
  async clearResult() {
    if (get().clearingResult) return;
    if (get().scanning) { get().notify.warning(t("task.warning.scanBusy")); return; }
    const token = ++runtime.scan.scanToken;
    set({ clearingResult: true });
    runtime.scan.disposeScanEvents?.();
    runtime.scan.disposeScanEvents = null;

    try {
      await api.clearLastResult();
      if (token === runtime.scan.scanToken) {
        set({
          result: null,
          live: [],
          inspectingId: null,
          stage: null,
          progressText: "",
          progressPercent: null,
          scanRead: 0,
          scanPending: null,
          scanEta: null,
          scanError: null,
          restored: false,
          baselineProfiles: [],
          scanTask: idleTask(),
        });
      }
      get().notify.success(t("notice.resultCleared"));
    } catch (e) {
      const detail = formatUserError(e);
      get().notify.error(t("notice.resultClearFailed", { detail }));
    } finally {
      set({ clearingResult: false });
    }
  },
  };
};
