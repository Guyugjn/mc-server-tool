import { useEffect } from "react";
import { IN_TAURI } from "../lib/bridge";
import { useApp } from "../store/app";
import { t } from "../i18n";

/** 桌面真路径由 App 全局拖放路由导入；浏览器拖放不能伪造本机路径。 */
export function PackDropHint() {
  const notify = useApp((s) => s.notify);
  const allow = useApp((s) => s.config?.ui?.allow_drag_drop ?? true);

  useEffect(() => {
    let disposed = false;
    const isPack = (name: string) => /\.(?:zip|mrpack)$/i.test(name);
    const show = (names: readonly string[]) => {
      const current = useApp.getState();
      if (disposed || !allow || current.module !== "build" || !names.some(isPack)) return;
      const locked = current.building || current.scanning || current.importBusy ||
        current.applyTask.status === "running" || current.applyTask.status === "cancelling";
      notify.warning(t(locked ? "packImport.locked" : "packImport.browserDrop"));
    };
    const dragOver = (event: DragEvent) => {
      if (Array.from(event.dataTransfer?.types ?? []).includes("Files")) event.preventDefault();
    };
    const drop = (event: DragEvent) => {
      if (!event.dataTransfer?.files.length) return;
      event.preventDefault();
      if (!IN_TAURI) show(Array.from(event.dataTransfer.files, (file) => file.name));
    };
    window.addEventListener("dragover", dragOver);
    window.addEventListener("drop", drop);
    return () => {
      disposed = true;
      window.removeEventListener("dragover", dragOver);
      window.removeEventListener("drop", drop);
    };
  }, [allow, notify]);
  return null;
}
