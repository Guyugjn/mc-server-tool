import type { StateCreator } from "zustand";
import type { BuildProgressPayload, LaunchAttempt } from "../lib/types";
import { idleTask } from "../lib/types";
import * as api from "../lib/bridge";
import { formatUserError } from "../lib/bridge";
import { t } from "../i18n";
import { isAppClosing } from "../lib/task-admission";
import { isCompleteScanFor } from "../lib/flow";
import { modsDirOfInstanceRoot, normalizeDirPath } from "../lib/paths";
import type { AppState } from "./app-types";
import type { GenerationState, RepairSession } from "./generation-state";
import { runtime } from "./store-session";
import { taskCancelled, taskFailed, taskSuccess } from "./store-helpers";

type GenerationActions = Pick<GenerationState,
  "dispatchBuildCancel" | "dismissClientSwitched" | "runLaunchRepair" | "dismissRepairPlan" | "probeClient" |
  "findJava" | "setJavaPath" | "inspectJava" | "startBuild" | "cancelBuild">;

/** 客户端实例探测、Java 选择、生成与启动修复。 */
export const createGenerationActions: StateCreator<AppState, [], [], GenerationActions> = (set, get) => ({
  setJavaPath: (javaPath) => {
    runtime.javaSelectionSeq += 1;
    set({ javaPath });
  },
  dismissClientSwitched: () => set({ clientSwitched: false }),

  async probeClient(root, allowUnrecognized = false, imported) {
    if (get().importBusy && (!imported || get().importResult !== imported || get().importInstance.status !== "loading")) {
      get().notify.warning(t("packImport.locked"));
      return;
    }
    /*
     * 请求序号：只认最后一次探测。
     *
     * ⚠ 用户可能连着选两次目录（先 A 后 B，或手快点了两下）。探测要读
     * 目录结构、可能还要读 jar 判断加载器，两次的响应顺序**不保证**。
     * 没有序号校验时，A 的结果晚到就会覆盖 B——界面上是 A 的加载器与
     * 版本，`last_client_root` 也被写成 A，用户以为选的是 B。
     *
     * 这与 `refreshBackground` / `refreshAdaptiveTextOnly` 用的 `bgSeq`
     * 是同一套手法。catch 分支也要校验：一次失败的旧探测不该把
     * 新选中的实例清成 null。
     */
    const seq = ++runtime.probeSeq;

    if (!imported) set({ buildError: null });
    try {
      const inst = await api.probeClientInstance(root, allowUnrecognized);
      if (seq !== runtime.probeSeq || (imported && get().importResult !== imported)) return;

      // ⚠ 切换客户端实例必须清掉与「旧实例」绑定的状态。
      //
      // 文档 P0「重新选择客户端实例后旧状态残留」：换了一个游戏版本
      // 或加载器之后，旧实例的 Java、复制目录、构建结果全部继续显示，
      // 用户会拿着「Java 17 + 旧目录勾选」去搭一个 1.21 的服。
      //
      // 重置范围要分清（文档 13.4 的分类）：
      // - 与实例绑定 → 必须重置：javaPath、buildResult、buildError
      // - 用户全局偏好 → 保留：zipAfter / verifyLaunch / acceptEula（在页面 state 里）
      // - 输出路径 → 保留但提示「沿用上次输出目录」
      //
      // `javaScanned` **不重置**：Java 是机器上装的东西，不随整合包变。
      // 重置它会让用户每换一次实例就多跑十几次 `java -version`。
      const changed = get().clientInstance?.root !== inst.root;
      const javaSeq = ++runtime.javaSelectionSeq;
      // 生成流程的分类对象就是当前实例的 mods，不要求用户重复选目录。
      // 同一路径复用已有结果；换实例时由目录切换统一清除旧分类。
      get().setSelectedDir(modsDirOfInstanceRoot(inst.root));
      set({
        clientInstance: inst,
        clientSwitched: changed,
        javaPath: "",
        launchRepair: null,
        buildResult: null,
        buildFailureDir: null,
        buildFailureAttempt: null,
        buildError: null,
        buildTask: idleTask(),
        ...(imported ? { importBusy: false, importInstance: { status: "loaded", root: inst.root } as const } : {}),
      });

      await get().patchConfig((c) => {
        c.paths.last_client_root = root;
      });
      if (seq !== runtime.probeSeq) return;

      // 探测出游戏版本后顺手挑一个合适的 Java。
      //
      // 用户不该自己去列表里判断「1.20.6 到底要 17 还是 21」——差一个小版本
      // 就崩，而崩了之后的报错是 Java 自己的 UnsupportedClassVersionError，
      // 跟「选错 Java」很难联系起来。
      //
      // 这里与之前不同：**无论有没有旧的 javaPath 都要重新挑**。
      // 上面已经把它清空了，而「保留用户手选的 Java」在切换实例时是错的——
      // 那个 Java 是给旧实例选的。
      if (inst.game_version) {
        try {
          const picked = await api.pickJavaFor(inst.game_version);
          // 自动挑 Java 比探测本身更慢，这里更要挡住过期结果：
          // 晚到的旧实例挑选结果会把新实例的 Java 覆盖掉
          if (seq === runtime.probeSeq && javaSeq === runtime.javaSelectionSeq && picked) {
            set({ javaPath: picked.path });
          }
        } catch (e) {
          if (seq !== runtime.probeSeq) return;
          // 自动挑选失败不该打断探测流程，用户仍可手动选。
          // 但要说一声，否则用户面对一个空的 Java 列表不知道为什么。
          get().notify.warning(
            t("error.withNextStep", { detail: formatUserError(e) }),
          );
        }
      }
    } catch (e) {
      // 过期探测的失败不能清掉新实例
      if (seq !== runtime.probeSeq || (imported && get().importResult !== imported)) return;
      const detail = formatUserError(e);
      if (imported) {
        if (get().importInstance.status === "loading") {
          set({ importBusy: false, importInstance: { status: "failed", error: detail } });
        } else {
          get().notify.warning(t("error.withNextStep", { detail }));
        }
      } else {
        set({ clientInstance: null, buildError: detail });
      }
    }
  },

  /**
   * 扫描本机 Java。
   *
   * `force = false` 时，如果已经扫过了就直接返回——
   * 用户每切一次页面都重扫一遍既慢又没必要（每次要跑十几次 java -version）。
   * 只有用户主动点「重新扫描」才传 true。
   */
  async findJava(force = false) {
    const cur = get();

    // 已扫过且非强制：什么都不做。用列表长度判断，不用 undefined，
    // 因为「扫过但一个都没找到」也是有效结果，不该反复重扫。
    if (!force && cur.javaScanned) return;

    // 正在扫：避免连点导致并发跑两次
    if (cur.javaLoading) return;

    set({ javaLoading: true, buildError: null });
    try {
      const list = await api.findJavaRuntimes(force);
      const previous = get();
      const selection = runtime.javaSelectionSeq;
      const selected = previous.javaRuntimes.find((candidate) => candidate.path === previous.javaPath);
      let verified = selected;
      let invalid: string | null = null;
      if (force && selected && !list.some((candidate) => candidate.path === selected.path)) {
        try {
          verified = await api.inspectJava(selected.path);
          if (verified.path !== selected.path) throw new Error("Java 文件路径已变化，请重新选择。");
        } catch (error) {
          invalid = formatUserError(error);
        }
      }
      set((state) => {
        const same = selection === runtime.javaSelectionSeq && state.javaPath === previous.javaPath;
        const current = same ? verified : state.javaRuntimes.find((candidate) => candidate.path === state.javaPath);
        if (same && invalid !== null) {
          return { javaRuntimes: list, javaPath: "", buildError: invalid, javaScanned: true, javaLoading: false };
        }
        const merged = current && !list.some((candidate) => candidate.path === current.path)
          ? [current, ...list]
          : list;
        return { javaRuntimes: merged, javaScanned: true, javaLoading: false };
      });
    } catch (e) {
      set({
        javaLoading: false,
        buildError: e instanceof Error ? e.message : String(e),
      });
    }
  },

  async inspectJava(path) {
    try {
      const rt = await api.inspectJava(path);
      /*
       * ⚠ 必须按 path 去重。
       *
       * 用户手动指定的 java.exe 可能已经在自动扫描出来的列表里。
       * 不去重的话列表会多出一条一模一样的，而 `Build.tsx` 用
       * `key={j.path}` 渲染、`checked={javaPath === j.path}` 判选中——
       * 结果是 React 报重复 key，**两个 radio 同时显示选中**。
       */
      set((s) => ({
        javaRuntimes: [rt, ...s.javaRuntimes.filter((j) => j.path !== rt.path)],
        buildFailureDir: null,
        buildFailureAttempt: null,
        buildError: null,
      }));
      return true;
    } catch (e) {
      set({ buildError: e instanceof Error ? e.message : String(e) });
      return false;
    }
  },

  async startBuild(params) {
    const { config, clientInstance, live, result: classificationResult, selectedDir, scanning, building } = get();
    if (isAppClosing() || building || get().importBusy || !config || !clientInstance) return;
    const modsDir = modsDirOfInstanceRoot(clientInstance.root);
    if (scanning || get().clearingResult || normalizeDirPath(params.clientRoot) !== normalizeDirPath(clientInstance.root)
      || normalizeDirPath(selectedDir) !== normalizeDirPath(modsDir)
      || !isCompleteScanFor(classificationResult, modsDir)) {
      get().notify.warning(t("build.classify.needScan"));
      return;
    }
    if ([...live, ...classificationResult!.profiles].some((p) => p && p.verdict.requirement === "unresolved") && !params.acceptUnresolved) {
      get().notify.warning(t("build.classify.needReview"));
      return;
    }

    const warningRun = ++runtime.build.buildWarningRun;
    runtime.build.buildStarting = true;
    runtime.build.buildReady = false;
    runtime.build.buildCancelSent = false;
    // 确认只改变复制选择，不修改待确认标签及其证据。
    const serverMods = live
      .filter((p) => p && (p.verdict.requirement === "both-sides"
        || ((params.includeOptional ?? true) && p.verdict.requirement === "server-optional")
        || (params.acceptUnresolved && p.verdict.requirement === "unresolved")))
      .map((p) => p.file_name);

    set({
      building: true,
      buildFailureDir: null,
      buildFailureAttempt: null,
      buildError: null,
      launchRepair: null,
      buildResult: null,
      buildStageText: t("build.preparing"),
      buildPercent: null,
      buildTask: {
        status: "running",
        stage: t("build.preparing"),
        percent: null,
        current: null,
        error: null,
        retryable: false,
        logPath: null,
        done: 0,
        total: serverMods.length,
      },
    });

    // 与 runScan 同样的两个约束：监听器必须在 try 内创建（否则失败时
    // 前面的监听退不掉），事件必须按 run_id 过滤（否则上一轮构建的
    // 尾部事件会污染新一轮的进度文案）。
    let myRun = 0;
    const previousRun = runtime.build.lastBuildRun;
    let active = true;
    let terminalCancelled = false;
    let terminalProgress = false;
    let unlisten: (() => void) | undefined;

    try {
      unlisten = await api.onBuildProgress((p: BuildProgressPayload) => {
        if (!active || terminalProgress || runtime.build.buildStarting || p.run_id <= previousRun || (myRun !== 0 && p.run_id !== myRun)) return;
        myRun = p.run_id;
        runtime.build.buildReady = true;
        if (get().buildTask.status === "cancelling") void get().dispatchBuildCancel();
        runtime.build.lastBuildRun = Math.max(runtime.build.lastBuildRun, p.run_id);
        if (p.stage.kind === "failed") {
          terminalCancelled = p.stage.cancelled === true;
          get().warnTask(`build-${warningRun}`, "build", p.stage.error, terminalCancelled ? "cancelled" : "failed");
        } else if (p.stage.kind === "advisory") {
          get().notify.warning(p.stage.message);
          return;
        }
        terminalProgress = p.stage.kind === "done" || p.stage.kind === "failed";
        const { text, percent, progressLabel } = api.describeBuildStage(p.stage);
        set((s) => ({
          buildStageText: text,
          buildPercent: percent,
          buildTask: {
            ...s.buildTask,
            // 取消中不被进度事件推回运行中，理由同 runScan
            status: s.buildTask.status === "cancelling" ? "cancelling" : "running",
            stage: text,
            percent: s.buildTask.status === "cancelling" ? null : percent,
            progressLabel: s.buildTask.status === "cancelling" ? undefined : progressLabel,
            // 失败阶段本身就带着可展示的原因，直接落到任务状态里，
            // 不用等命令返回——Forge 安装失败时命令可能还要几十秒才返回
            ...(p.stage.kind === "failed"
              ? {
                  status: p.stage.cancelled === true ? "cancelled" as const : "failed" as const,
                  error: p.stage.error,
                  retryable: p.stage.retryable,
                  stage: p.stage.stage_label,
                }
              : {}),
          },
        }));
      });

      if (get().buildTask.status === "cancelling") {
        runtime.build.buildStarting = false;
        active = false;
        get().warnTask(`build-${warningRun}`, "build", t("task.warning.cancelled"), "cancelled");
        set({ building: false, buildTask: taskCancelled(0, serverMods.length, t("task.warning.cancelled")) });
        return;
      }
      runtime.build.buildStarting = false;
      const result = await api.startBuild({
        client_root: params.clientRoot,
        world_name: params.worldName ?? null,
        loader: clientInstance.loader,
        loader_version: clientInstance.loader_version?.trim() || null,
        game_version: clientInstance.game_version?.trim() || null,
        java_path: params.javaPath,
        copy_dirs: params.copyDirs,
        copy_dirs_resolved: true,
        copy_specs: params.copySpecs ?? [],
        jvm: config.server.jvm,
        properties: config.server.properties,
        verify_launch: params.verifyLaunch,
        check_launch: params.checkLaunch,
        zip_after: params.zipAfter,
        zip_only: params.zipOnly ?? false,
        server_icon: params.serverIcon,
        accept_eula: params.acceptEula,
        accept_java_risk: params.acceptJavaRisk,
        include_optional: params.includeOptional ?? true,
        include_unresolved: params.acceptUnresolved ?? false,
        classification_run_id: classificationResult!.run_id,
        classification_finished_at: classificationResult!.finished_at,
        server_mods: serverMods,
        server_mods_resolved: true,
        dependency_preflight_token: params.dependencyPreflightToken,
      });
      myRun = result.run_id;
      runtime.build.lastBuildRun = Math.max(runtime.build.lastBuildRun, result.run_id);
      active = false;
      if (get().buildTask.status === "cancelling") get().warnTask(`build-late-${warningRun}`, "build", t("task.warning.cancelTooLate"), "cancelFailed");

      // 文件已生成不代表开服验证成功；保留诊断结果并要求确认失败。
      const launchFailure = result.launch_failed
        ? [result.diagnosis?.summary ?? t("build.launchVerifiedFailed"), result.launch_log].filter(Boolean).join("\n")
        : null;
      if (launchFailure) get().warnTask(`build-${warningRun}`, "build", launchFailure, "failed");
      set({
        buildResult: result,
        building: false,
        buildPercent: launchFailure ? null : 100,
        buildStageText: launchFailure ? t("build.launchVerifiedFailed") : t("build.done"),
        buildTask: launchFailure
          ? taskFailed(t("build.launchVerifiedFailed"), launchFailure, {
              retryable: true,
              done: result.copied_mods,
              total: result.copied_mods,
              logPath: result.launch_log,
            })
          : taskSuccess(
              result.copied_mods,
              result.copied_mods,
              t("build.done"),
            ),
      });

    } catch (e) {
      active = false;
      const error = e && typeof e === "object" ? e as Record<string, unknown> : {};
      const detail = typeof error.message === "string" ? error.message : formatUserError(e);
      const outDir = typeof error.out_dir === "string" ? error.out_dir : null;
      const installLog = typeof error.install_log === "string" ? error.install_log : null;
      const observation = error.launch_attempt as Partial<LaunchAttempt> | null | undefined;
      const launchAttempt = observation && typeof observation.attempt_id === "string" &&
        typeof observation.log_path === "string" && typeof observation.observation_path === "string" &&
        typeof observation.duration_ms === "number" ? observation as LaunchAttempt : null;
      get().warnTask(`build-${warningRun}`, "build", detail, terminalCancelled ? "cancelled" : "failed");
      set((s) => ({
        building: false,
        buildError: detail,
        buildPercent: null,
        buildFailureDir: outDir,
        buildFailureAttempt: launchAttempt,
        // 失败摘要留在任务状态里，页面顶部能直接看到；
        // buildError 保留给「预检查就失败」这类没有阶段事件的场景。
        buildTask:
          terminalCancelled
            ? { ...taskCancelled(s.buildTask.done, s.buildTask.total, t("task.warning.cancelled")), logPath: installLog }
            : s.buildTask.status === "failed"
            ? { ...s.buildTask, logPath: installLog }
            : taskFailed(t("task.buildTitle"), detail, {
                retryable: true,
                logPath: installLog,
                done: s.buildTask.done,
                total: s.buildTask.total,
              }),
      }));
    } finally {
      if (warningRun === runtime.build.buildWarningRun) {
        runtime.build.buildStarting = false;
        runtime.build.buildReady = true;
        runtime.build.buildCancelSent = false;
      }
      unlisten?.();
    }
  },

  dismissRepairPlan() {
    const session = get().launchRepair;
    if (session?.view && !session.busy) set({ launchRepair: { ...session, view: { ...session.view, action: null } } });
  },

  async runLaunchRepair(operation, runId, attemptId, planId) {
    const before = get();
    const result = before.buildResult;
    const previous = before.launchRepair?.runId === runId ? before.launchRepair : null;
    const view = previous?.view ?? null;
    if (isAppClosing() || !api.IN_TAURI || before.building || before.importBusy || before.scanning ||
        previous?.busy ||
        !result?.repair_available || result.run_id !== runId ||
        (view?.attempt_id ?? result.launch_attempts?.at(-1)?.attempt_id) !== attemptId) return;
    if (operation === "apply" && (!planId || view?.action?.plan_id !== planId || view.stop_reason || view.round > view.max_rounds)) return;
    if (operation === "undo" && (previous?.error || !planId || view?.undo_plan_id !== planId)) return;
    const busyText = t(operation === "preview" ? "repair.previewing" : operation === "undo" ? "repair.undoing" : "repair.running");
    const session: RepairSession = { runId, view: view && { ...view, action: null }, busy: operation, error: null };
    // 复验复用构建停止/关窗守卫；预览与撤销没有 Java 子进程，等待命令落定即可。
    const seq = ++runtime.build.buildWarningRun;
    runtime.build.buildReady = operation === "apply";
    runtime.build.buildCancelSent = false;
    set({ launchRepair: session, building: true, buildStageText: busyText, buildPercent: null,
      buildTask: { ...idleTask(), status: "running", stage: busyText } });
    let nextSession: RepairSession = { ...session, busy: null };
    try {
      const reply = operation === "preview" ? await api.previewLaunchRepair(runId, attemptId)
        : operation === "apply" ? await api.applyLaunchRepair(runId, attemptId, planId!)
        : await api.undoLaunchRepair(runId, attemptId, planId!);
      if (reply.run_id !== runId || !reply.attempt_id) throw new Error(t("repair.invalid"));
      // 只有用户刚刚预览过的方案可确认，应用回执不能授权下一轮。
      nextSession = { runId, view: operation === "preview" ? reply : { ...reply, action: null }, busy: null, error: null };
    } catch (error) {
      const detail = formatUserError(error);
      nextSession.error = t("repair.refreshError", { reason: detail });
    } finally {
      if (runtime.build.buildWarningRun === seq) {
        runtime.build.buildReady = true;
        runtime.build.buildCancelSent = false;
        const sameBuild = get().buildResult === result;
        set({ building: false, ...(sameBuild ? { launchRepair: nextSession, buildTask: before.buildTask,
          buildStageText: before.buildStageText, buildPercent: before.buildPercent } : { launchRepair: null }) });
      }
    }
  },

  async cancelBuild() {
    const task = get().buildTask;
    if (!get().building || task.status !== "running") return;
    runtime.build.buildCancelSent = false;
    // 立刻切到「取消中」，按钮随即不可点（文档 P2 明确要求）
    set((s) => ({
      buildStageText: t("classify.stopping"),
      buildTask:
        s.buildTask.status === "running"
          ? { ...s.buildTask, status: "cancelling", stage: t("task.cancelling") }
          : s.buildTask,
    }));

    if (!runtime.build.buildStarting && runtime.build.buildReady) await get().dispatchBuildCancel();
  },

  async dispatchBuildCancel() {
    if (runtime.build.buildCancelSent || !get().building || get().buildTask.status !== "cancelling") return;
    runtime.build.buildCancelSent = true;
    const run = runtime.build.buildWarningRun;
    try {
      const accepted = await api.cancelBuild();
      if (!accepted && run === runtime.build.buildWarningRun && get().launchRepair?.busy === "apply") {
        throw new Error(t("repair.cancelFailed"));
      }
    } catch (e) {
      if (run !== runtime.build.buildWarningRun || !get().building) return;
      if (run === runtime.build.buildWarningRun) runtime.build.buildCancelSent = false;
      get().warnTask(`build-cancel-${++runtime.cancelWarningSequence}`, "build", formatUserError(e), "cancelFailed");
      set((s) => run === runtime.build.buildWarningRun && s.building && s.buildTask.status === "cancelling"
        ? { buildStageText: t("task.buildTitle"), buildTask: { ...s.buildTask, status: "running", stage: t("task.buildTitle") } }
        : {});
      get().notify.warning(
        t("error.withNextStep", { detail: formatUserError(e) }),
      );
    }
  },
});
