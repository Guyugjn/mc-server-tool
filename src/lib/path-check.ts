import { probePath, type PathKind, type PathProbeResult } from "./bridge";
import { t } from "../i18n";

interface Prompt {
  scope: string;
  result: PathProbeResult;
  path: string;
  resolve: (accepted: boolean) => void;
}

let prompt: Prompt | null = null;
const listeners = new Set<() => void>();
const generations = new Map<string, number>();
const accepted = new Map<string, string>();
const emit = () => listeners.forEach((listener) => listener());

export function subscribePathPrompt(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export function getPathPrompt() { return prompt; }
export function wasPathWarningAccepted(scope: string, path: string, kind: PathKind, sourcePath?: string | null): boolean {
  return accepted.get(scope) === JSON.stringify([path, kind, sourcePath ?? null]);
}
export function answerPathPrompt(value: boolean) {
  const previous = prompt;
  prompt = null;
  emit();
  previous?.resolve(value);
}

export function invalidatePathCheck(scope: string) {
  generations.set(scope, (generations.get(scope) ?? 0) + 1);
  accepted.delete(scope);
  if (prompt?.scope === scope) answerPathPrompt(false);
}

export async function confirmPathAction(path: string, message: string, scope: string): Promise<boolean> {
  const generation = (generations.get(scope) ?? 0) + 1;
  generations.set(scope, generation);
  const key = JSON.stringify([path, message]);
  if (accepted.get(scope) === key) return true;
  accepted.delete(scope);
  if (prompt) answerPathPrompt(false);
  const proceed = await new Promise<boolean>((resolve) => {
    prompt = { scope, path, resolve, result: { severity: "warning", message, suggested_path: null, can_continue: true } };
    emit();
  });
  if (!proceed || generations.get(scope) !== generation) return false;
  accepted.set(scope, key);
  return true;
}

export async function checkPath(
  path: string,
  kind: PathKind,
  options: { scope: string; sourcePath?: string | null },
): Promise<boolean> {
  const { scope, sourcePath } = options;
  const generation = (generations.get(scope) ?? 0) + 1;
  generations.set(scope, generation);
  const key = JSON.stringify([path, kind, sourcePath ?? null]);
  if (accepted.get(scope) !== key) accepted.delete(scope);
  const current = () => generations.get(scope) === generation;
  let result: PathProbeResult;
  try {
    result = await probePath(path, kind, sourcePath);
  } catch (error) {
    result = { severity: "error", message: `路径检查失败：${error instanceof Error ? error.message : String(error)}`, suggested_path: null, can_continue: false };
  }
  if (!current()) return false;
  if (kind === "java" && result.severity !== "error") {
    result = { ...result, severity: "warning", can_continue: true, message: `${result.message}\n${t("pathCheck.javaExecute")}`.trim() };
  }
  if (result.severity === "ok") return true;
  if (result.severity === "warning" && result.can_continue && accepted.get(scope) === key) return true;
  if (prompt) answerPathPrompt(false);
  const proceed = await new Promise<boolean>((resolve) => {
    prompt = { scope, result, path, resolve };
    emit();
  });
  if (!current() || !proceed || result.severity !== "warning" || !result.can_continue) return false;
  accepted.set(scope, key);
  return true;
}
