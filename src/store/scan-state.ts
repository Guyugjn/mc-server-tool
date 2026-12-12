import type { ModProfile, ScanResult, ScanStage, StageEstimate, OverrideContext, SideRequirement, TaskState } from "../lib/types";
import type { ExportMode, ExportResult } from "../lib/bridge";
import type { ClassifyLogState } from "./classify-log";

export interface ScanState {
  scanTask: TaskState;
  scanning: boolean;
  clearingResult: boolean;
  stage: ScanStage | null;
  progressText: string;
  progressPercent: number | null;
  scanRead: number;
  scanPending: number | null;
  scanEta: StageEstimate | null;
  scanEventRunId: number;
  /** 逐条填充中的实时列表 */
  live: ModProfile[];
  result: ScanResult | null;
  scanError: string | null;
  selectedDir: string;
  /** 结果是否来自上次会话（用于提示「这是上次的结果」） */
  restored: boolean;
  /**
   * 未经改判覆盖的原始判定快照。
   *
   * 撤销改判时要靠它把自动结论还回去。不能拿 `result.profiles` 当基线，
   * 因为那份里已经有一条被换成手工结论了。
   * 只保存扫描或快照中未含人工裁决的档案；被覆盖且没有旧自动值的项不入基线。
   * 局部重扫更新对应档案，全量回退仅沿用同目录、同文件属性的已知自动结论。
   */
  baselineProfiles: ModProfile[];
  /**
   * 换一个要扫描的目录。
   *
   * ⚠ **不是纯 set**。旧实现只改 `selectedDir`，结果列表与统计卡
   * 仍然属于上一个目录：用户选完 B 目录，顶栏副标题还写着
   * 「分类完成 128 个」，表格里全是 A 的条目，点开始分类前他无法分辨
   * 「这是 B 的结果」还是「这是 A 的残留」。
   *
   * 所以换目录时把与**那一次扫描**绑定的东西一起清掉；
   * 同一目录重复选（点两次「浏览」选同一个文件夹）不触发清空，
   * 否则用户只是想重新确认路径就把结果弄丢了。
   */
  setSelectedDir: (d: string) => void;
  runScan: (options?: { autoOutput?: boolean }) => Promise<void>;
  /** 只重扫上次结果里仍是「待确认」的那些 */
  recheckPending: () => Promise<void>;
  cancel: () => Promise<void>;
  dispatchScanCancel: () => Promise<void>;
  clearResult: () => Promise<void>;

  setOverride: (
    modId: string,
    requirement: SideRequirement,
    note: string,
    context?: OverrideContext,
  ) => Promise<void>;
  clearOverride: (modId: string, recordKey?: string) => Promise<void>;
  clearAllOverrides: () => Promise<void>;

  /**
   * 分类过程日志。
   *
   * 只保留最近若干条：它是排查现场，不是审计记录。界面按需筛选，
   * 不在这里做过滤——过滤属于视图，属于状态只会让两份列表不同步。
   */
  classifyLog: ClassifyLogState;
  classifyLogProblems: number;
  /** 因超出上限被丢弃的条数 */
  classifyLogDropped: number;
  /** 区间计数预算耗尽时仅提供已知下界，等待后端快照校准。 */
  classifyLogDroppedAtLeast: boolean;
  /** 开始记录分类日志（新一轮扫描前调用） */
  resetClassifyLog: () => Promise<void>;
  /** 扫描结束后核对日志范围，仅补取缺失区间。 */
  refreshClassifyLog: (runId?: number) => Promise<void>;
  exportClassifyLog: (mode?: ExportMode, runId?: number) => Promise<ExportResult>;
  copySummary: () => Promise<boolean>;
}
