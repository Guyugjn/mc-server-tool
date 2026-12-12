import { ClassifyLogBuffer } from "./classify-log";
import type { Config } from "../lib/types";
import { createAppearanceRuntime } from "./appearance-runtime";
import { createImportRuntime } from "./import-state";

/**
 * 全局 store 的运行时状态。
 *
 * 集中管理进行中的请求、序号和在途 Promise。
 */
export function createStoreRuntime() {
  return {
    initFlight: null as Promise<void> | null,
    appearance: createAppearanceRuntime(),
    packImport: createImportRuntime(),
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
