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
  const scan = {
    scanToken: 0,
    disposeScanEvents: null as (() => void) | null,
    scanStarting: false,
    scanReady: true,
    scanCancelSent: false,
  };
  const build = {
    buildWarningRun: 0,
    lastBuildRun: 0,
    buildStarting: false,
    buildReady: true,
    buildCancelSent: false,
  };
  const classifyLog = {
    unlistenClassifyLog: null as (() => void) | null,
    classifyLogGeneration: 0,
    classifyLogRun: null as number | null,
    lastClassifyLogRun: 0,
    classifyLogBuffer: new ClassifyLogBuffer(),
    classifyLogTimer: null as ReturnType<typeof setTimeout> | null,
  };
  const config = {
    pendingConfig: null as Config | null,
    pendingConfigBefore: null as Config | null,
    configSaveTimer: null as ReturnType<typeof setTimeout> | null,
    configSaveFlight: null as Promise<void> | null,
    /** 外观与后台写入登记的待完成句柄；配置落盘只等待这里，不读取各域内部字段。 */
    pendingWrites: new Set<Promise<unknown>>(),
    lastConfigSaveError: null as string | null,
    failedConfig: null as { desired: Config; before: Config } | null,
    configRecovering: false,
    configRecoveryBlocked: false,
    scheduledResolvers: [] as (() => void)[],
  };
  return {
    initFlight: null as Promise<void> | null,
    appearance: createAppearanceRuntime(),
    packImport: createImportRuntime(),
    probeSeq: 0,
    javaSelectionSeq: 0,
    noticeSeq: 0,
    cancelWarningSequence: 0,
    scan,
    build,
    classifyLog,
    config,
  };
}
