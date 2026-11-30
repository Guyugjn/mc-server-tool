import { ClassifyLogBuffer } from "./classify-log";
import type { OutputRequest } from "../lib/bridge";
import type { BackgroundConfig, Config, RequestedProfile } from "../lib/types";

export type ImportInstanceState =
  | { status: "idle" | "loading" }
  | { status: "loaded"; root: string }
  | { status: "failed"; error: string };

export type PackImportRun = {
  id: number;
  started: boolean;
  finished: boolean;
  stage: string;
  cancel: "idle" | "requested" | "waiting" | "accepted";
  cancelInFlight: boolean;
};

export type OutputSnapshot = { plan: OutputRequest; profiles: RequestedProfile[] };

/**
 * 全局 store 的运行时状态。
 *
 * 这些字段不是用户可见状态，而是「进行中的请求/序号/在途 Promise」。
 * 集中到一个对象后，测试可以调用 `resetStoreRuntime()` 一次性复位，
 * 不必再逐个记住隐藏在模块顶部的十几个变量。
 */
export function createStoreRuntime() {
  return {
    initFlight: null as Promise<void> | null,
    lastImportRun: 0,
    activePackImport: null as PackImportRun | null,
    bgSeq: 0,
    paletteSeq: 0,
    backgroundSaveFlight: null as Promise<void> | null,
    backgroundEditSeq: 0,
    appearanceEditSeq: { theme: 0, density: 0, skin: 0, scale: 0 },
    scaleApplications: new Set<Promise<void>>(),
    backgroundSaved: null as BackgroundConfig | null,
    backgroundFileFlight: null as Promise<void> | null,
    backgroundWaiting: new Set<Promise<void>>(),
    probeSeq: 0,
    javaSelectionSeq: 0,
    noticeSeq: 0,
    scanToken: 0,
    disposeScanEvents: null as (() => void) | null,
    buildWarningRun: 0,
    lastBuildRun: 0,
    scanStarting: false,
    buildStarting: false,
    cancelWarningSequence: 0,
    scanReady: true,
    buildReady: true,
    scanCancelSent: false,
    buildCancelSent: false,
    outputPreviewSeq: 0,
    outputSnapshot: null as OutputSnapshot | null,
    unlistenClassifyLog: null as (() => void) | null,
    classifyLogGeneration: 0,
    classifyLogRun: null as number | null,
    lastClassifyLogRun: 0,
    classifyLogBuffer: new ClassifyLogBuffer(),
    classifyLogTimer: null as ReturnType<typeof setTimeout> | null,
    pendingConfig: null as Config | null,
    pendingConfigBefore: null as Config | null,
    configSaveTimer: null as ReturnType<typeof setTimeout> | null,
    configSaveFlight: null as Promise<void> | null,
    lastConfigSaveError: null as string | null,
    failedConfig: null as { desired: Config; before: Config } | null,
    configRecovering: false,
    configRecoveryBlocked: false,
    scheduledResolvers: [] as (() => void)[],
  };
}

export type StoreRuntime = ReturnType<typeof createStoreRuntime>;

/** 测试或恢复出厂时把运行时状态复位到初始值。 */
export function resetStoreRuntime(runtime: StoreRuntime) {
  Object.assign(runtime, createStoreRuntime());
}
