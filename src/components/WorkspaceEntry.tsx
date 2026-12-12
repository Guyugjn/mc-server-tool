import type { ReactNode } from "react";
import { LauncherScene } from "./LauncherScene";
import "./workspace-entry.css";

/** 分类与生成的初始选择区。装饰仅占用宽窗口的剩余空间。 */
export function WorkspaceEntry({ children, empty }: { children: ReactNode; empty: boolean }) {
  return (
    <div className="workspace-entry" data-empty={empty}>
      <div className="workspace-entry-copy">{children}</div>
      {empty && <div className="workspace-entry-scene" aria-hidden="true"><LauncherScene /></div>}
    </div>
  );
}
