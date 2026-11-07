import { useEffect } from "react";
import { IN_TAURI } from "../lib/bridge";
import { useApp } from "../store/app";
import { t } from "../i18n";

/** 整合包必须先通过启动器安装；此处只检查文件名。 */
export function PackDropHint() {
  const notify = useApp((s) => s.notify);
  const allow = useApp((s) => s.config?.ui?.allow_drag_drop ?? true);

  useEffect(() => {
    let disposed = false;
    const isPack = (name: string) => /\.(?:zip|mrpack)$/i.test(name);
    const show = (names: readonly string[]) => {
      if (!disposed && allow && useApp.getState().module === "build" && names.some(isPack)) notify.warning(t("build.packDropHint"));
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
