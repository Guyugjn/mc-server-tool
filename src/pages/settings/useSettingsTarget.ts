import { useLayoutEffect, useRef } from "react";
import { useApp } from "../../store/app";
import type { SettingsSection } from "../../store/navigation-state";

export function useSettingsTarget<T extends HTMLElement>(section: SettingsSection, ready = true, reveal?: () => void) {
  const request = useApp((s) => s.settingsTarget?.section === section ? s.settingsTarget : null);
  const element = useRef<T>(null);

  useLayoutEffect(() => {
    if (!request || !ready || !element.current) return;
    reveal?.();
    element.current.focus({ preventScroll: true });
    element.current.scrollIntoView?.({ block: "nearest" });
  }, [request, ready, reveal]);

  return element;
}
