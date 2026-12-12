import type { BuildResult, ClientInstance, CopySpec, JavaRuntime, LaunchAttempt, LaunchRepairView, PackImportResult, TaskState } from "../lib/types";

export type RepairOperation = "preview" | "apply" | "undo";
export type RepairSession = {
  runId: number;
  view: LaunchRepairView | null;
  busy: RepairOperation | null;
  error: string | null;
};

export interface GenerationState {
  buildTask: TaskState;
  dispatchBuildCancel: () => Promise<void>;
  clientInstance: ClientInstance | null;
  dismissClientSwitched: () => void;
  /**
   * 刚刚切换过客户端实例。
   *
   * 只用来驱动一句提示，让用户知道「旧状态已经被清掉了」。
   * 自动重置是静默的，如果没有这句话，用户会觉得
   * 「我刚才选的 Java 怎么突然没了」。
   */
  clientSwitched: boolean;
  javaRuntimes: JavaRuntime[];
  building: boolean;
  buildStageText: string;
  buildPercent: number | null;
  buildResult: BuildResult | null;
  buildError: string | null;
  buildFailureDir: string | null;
  buildFailureAttempt: LaunchAttempt | null;
  launchRepair: RepairSession | null;
  runLaunchRepair: (operation: RepairOperation, runId: number, attemptId: string, planId?: string) => Promise<void>;
  dismissRepairPlan: () => void;
  probeClient: (root: string, allowUnrecognized?: boolean, imported?: PackImportResult) => Promise<void>;
  findJava: (force?: boolean) => Promise<void>;
  /** 是否已经扫描过 Java。用于避免每次进页面都重扫 */
  javaScanned: boolean;
  /** Java 扫描进行中 */
  javaLoading: boolean;
  /**
   * 当前选中的 java.exe 路径。
   *
   * 放在 store 而不是 Build 页的局部 state：探测客户端实例之后要
   * 按游戏版本自动挑一个 Java（`pickJavaFor`），而探测逻辑在 store 里。
   * 两边各存一份会出现「自动挑了但界面没变」。
   */
  javaPath: string;
  setJavaPath: (path: string) => void;
  inspectJava: (path: string) => Promise<boolean>;
  startBuild: (params: {
    clientRoot: string;
    worldName?: string | null;
    javaPath: string;
    copyDirs: string[];
    copySpecs?: CopySpec[];
    verifyLaunch: boolean;
    /** 开服检测：真的跑一次服务端，失败时把日志与诊断交出来 */
    checkLaunch: boolean;
    zipAfter: boolean;
    zipOnly?: boolean;
    /** 服务端图标来源图片路径；为空表示不生成 */
    serverIcon: string | null;
    acceptEula: boolean;
    /** 用户明确确认「就用这个低版本 Java 继续」 */
    acceptJavaRisk: boolean;
    /** 本次生成明确确认保留待确认项，不复用其它批次的确认。 */
    acceptUnresolved?: boolean;
    includeOptional?: boolean;
    dependencyPreflightToken?: string;
  }) => Promise<void>;
  cancelBuild: () => Promise<void>;
}
