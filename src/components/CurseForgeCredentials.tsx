/** 本机 CurseForge 凭据输入；已有密钥永不进入前端状态。 */
import { useEffect, useId, useRef, useState } from "react";
import { Button, Callout, Checkbox, Input, Section } from "./ui";
import { clearCurseForgeCredential, getCurseForgeCredentialStatus, IN_TAURI, setCurseForgeCredential, setCurseForgeScanConsent } from "../lib/bridge";
import type { CredentialStatus } from "../lib/types";
import { t } from "../i18n";

const ERROR_KEYS = { readFailed: "src.credential.readFailed", saveFailed: "src.credential.saveFailed", removeFailed: "src.credential.removeFailed", scanFailed: "src.credential.scanFailed" } as const;
const MESSAGE_KEYS = { saved: "src.credential.saved", removed: "src.credential.removed" } as const;
const MAX_KEY_BYTES = 2559;

type LocalCredentialStatus = CredentialStatus & { legacy_present?: boolean; storage_supported?: boolean };

function validCredential(value: string): boolean {
  return value.length >= 16 && value.length <= MAX_KEY_BYTES && !/[^\x21-\x7e]/.test(value);
}

export function CurseForgeCredentials() {
  const [status, setStatus] = useState<LocalCredentialStatus | null>(null);
  const configured = status?.configured ?? null;
  const legacyPresent = status?.legacy_present === true;
  const storageSupported = status?.storage_supported !== false;
  const [draft, setDraft] = useState("");
  const [reading, setReading] = useState(IN_TAURI);
  const [operation, setOperation] = useState<"save" | "remove" | "consent" | null>(null);
  const [invalid, setInvalid] = useState(false);
  const [error, setError] = useState<keyof typeof ERROR_KEYS | null>(null);
  const [message, setMessage] = useState<"saved" | "removed" | null>(null);
  const mounted = useRef(false);
  const busy = useRef(false);
  const sequence = useRef(0);
  const labelId = useId();
  const inputId = useId();
  const errorId = useId();

  async function readStatus() {
    if (!IN_TAURI || busy.current) return;
    const current = ++sequence.current;
    setReading(true);
    setError(null);
    try {
      const status = await getCurseForgeCredentialStatus();
      if (mounted.current && sequence.current === current) setStatus(status);
    } catch {
      if (mounted.current && sequence.current === current) setError("readFailed");
    } finally {
      if (mounted.current && sequence.current === current) setReading(false);
    }
  }

  useEffect(() => {
    mounted.current = true;
    void readStatus();
    return () => { mounted.current = false; sequence.current += 1; };
  }, []);

  async function save() {
    if (!IN_TAURI || !storageSupported || legacyPresent || busy.current) return;
    if (!validCredential(draft)) { setInvalid(true); return; }
    busy.current = true;
    sequence.current += 1;
    setReading(false);
    setOperation("save");
    setError(null);
    setMessage(null);
    setInvalid(false);
    const submitted = draft;
    // 提交后立即清空；失败时也不把密钥带回输入框或错误信息。
    setDraft("");
    try {
      const status = await setCurseForgeCredential(submitted);
      if (mounted.current) { setStatus(status); setMessage("saved"); }
    } catch {
      if (mounted.current) setError("saveFailed");
    } finally {
      busy.current = false;
      if (mounted.current) setOperation(null);
    }
  }

  async function remove() {
    if (!IN_TAURI || busy.current) return;
    busy.current = true;
    sequence.current += 1;
    setReading(false);
    setOperation("remove");
    setDraft("");
    setInvalid(false);
    setError(null);
    setMessage(null);
    try {
      const status = await clearCurseForgeCredential();
      if (mounted.current) { setStatus(status); setMessage("removed"); }
    } catch {
      if (mounted.current) setError("removeFailed");
    } finally {
      busy.current = false;
      if (mounted.current) setOperation(null);
    }
  }

  async function changeConsent(allowed: boolean) {
    if (!IN_TAURI || !configured || !storageSupported || legacyPresent || reading || busy.current) return;
    busy.current = true;
    sequence.current += 1;
    setOperation("consent");
    setError(null);
    setMessage(null);
    try {
      const updated = await setCurseForgeScanConsent(allowed);
      if (mounted.current) setStatus(updated);
    } catch {
      if (mounted.current) setError("scanFailed");
    } finally {
      busy.current = false;
      if (mounted.current) setOperation(null);
    }
  }

  const busyOperation = operation !== null;
  return (
    <Section title={t("src.credential.title")} description={t("src.credential.description")} panel={false}>
      <div className="space-y-3 px-4 py-2.5">
        <p className="text-micro leading-relaxed text-ink-faint">{t("src.credential.notice")}</p>
        <p role="status" aria-live="polite" className="text-meta text-ink-muted">
          {!IN_TAURI ? t("src.credential.desktopOnly") : reading ? t("src.credential.reading") : !storageSupported ? t("src.credential.unsupported") : configured === null ? t("src.credential.readFailed") : configured ? t("src.credential.configured") : t("src.credential.missing")}
        </p>
        {legacyPresent && (
          <Callout tone="warning">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span>{t("src.credential.legacyNotice")}</span>
              <Button
                disabled={!IN_TAURI || busyOperation}
                onClick={() => void remove()}
              >
                {operation === "remove" ? t("src.credential.legacyRemoving") : t("src.credential.legacyRemove")}
              </Button>
            </div>
          </Callout>
        )}
        <div className="space-y-1.5">
          <label id={labelId} htmlFor={inputId} className="text-meta font-medium">{t("src.credential.label")}</label>
          <Input
            id={inputId}
            type="password"
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            aria-labelledby={labelId}
            aria-describedby={invalid ? errorId : undefined}
            aria-invalid={invalid}
            placeholder={t("src.credential.placeholder")}
            maxLength={MAX_KEY_BYTES}
            value={draft}
            disabled={!IN_TAURI || !storageSupported || legacyPresent || busyOperation}
            onChange={(event) => { setDraft(event.target.value); setInvalid(false); setMessage(null); }}
            onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); void save(); } }}
          />
          {invalid && <p id={errorId} role="alert" className="text-micro text-unsure">{t("src.credential.invalid")}</p>}
        </div>
        <div className="flex flex-wrap gap-2">
          <Button disabled={!IN_TAURI || !storageSupported || legacyPresent || busyOperation || draft.length === 0} onClick={() => void save()}>{operation === "save" ? t("src.credential.saving") : t("src.credential.save")}</Button>
          <Button variant="ghost" disabled={!IN_TAURI || busyOperation || (!legacyPresent && configured === false && error === null)} onClick={() => void remove()}>{operation === "remove" ? t("src.credential.removing") : t("src.credential.remove")}</Button>
          {error === "readFailed" && <Button variant="ghost" disabled={busyOperation || reading} onClick={() => void readStatus()}>{t("src.credential.retry")}</Button>}
        </div>
        <Checkbox
          label={t("src.credential.scanLabel")}
          hint={t("src.credential.scanNotice")}
          checked={status?.scan_allowed === true}
          disabled={!IN_TAURI || !configured || !storageSupported || legacyPresent || reading || busyOperation}
          onChange={(allowed) => void changeConsent(allowed)}
        />
        {error && <Callout tone="warning">{t(ERROR_KEYS[error])}</Callout>}
        {message && <p role="status" className="text-micro text-keep">{t(MESSAGE_KEYS[message])}</p>}
      </div>
    </Section>
  );
}
