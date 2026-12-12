import { canGenerate, type FlowInput } from "./flow";
import type { ClientInstance, JavaRuntime, TaskState } from "./types";

export function buildJavaAssessment(required: number | null, runtime: JavaRuntime | null) {
  const java32Bit = runtime?.arch === "32";
  const javaTooLow = required !== null && runtime !== null && runtime.major < required;
  // 未识别版本不猜测；没有路径时由生成门槛阻断，有手填路径时仍由后端检查。
  return { java32Bit, javaRisky: javaTooLow || java32Bit };
}

export function buildEnvironmentBlockers(
  instance: ClientInstance | null,
  runtime: JavaRuntime | null,
  javaRiskAccepted: boolean,
): ("quilt" | "unknownLoader" | "java32" | "javaVersion")[] {
  const blockers: ReturnType<typeof buildEnvironmentBlockers> = [];
  const capability = instance?.loader_capabilities.auto_install;
  if (instance && capability !== "supported") blockers.push(capability === "unsupported-quilt" ? "quilt" : "unknownLoader");
  const { java32Bit, javaRisky } = buildJavaAssessment(instance?.required_java ?? null, runtime);
  if (javaRisky && !javaRiskAccepted) blockers.push(java32Bit ? "java32" : "javaVersion");
  return blockers;
}

export function canStartBuild(input: {
  flow: FlowInput;
  building: boolean;
  importBusy: boolean;
  pickingInstance: boolean;
  javaLoading: boolean;
  environmentBlocked: boolean;
  status: TaskState["status"];
  desktop: boolean;
}): boolean {
  const { flow, building, importBusy, pickingInstance, javaLoading, environmentBlocked, status, desktop } = input;
  return desktop && flow.hasInstance && flow.hasJava && flow.hasResult && canGenerate(flow) &&
    !building && !importBusy && !pickingInstance && !javaLoading && !environmentBlocked &&
    status !== "running" && status !== "cancelling";
}
