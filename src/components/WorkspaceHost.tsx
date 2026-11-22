import { createContext, useContext, useEffect, useState, type ReactNode } from "react";

export const WorkspaceActiveContext = createContext(true);

/** 首次访问才挂载；隐藏时保留当前表单、滚动位置和在途任务上下文。 */
export function WorkspaceHost({ active, children }: { active: boolean; children: ReactNode }) {
  const parentActive = useContext(WorkspaceActiveContext);
  const [visited, setVisited] = useState(active);

  useEffect(() => {
    if (active) setVisited(true);
  }, [active]);

  if (!active && !visited) return null;

  return (
    <div
      data-workspace-host
      hidden={!active}
      inert={!active}
      aria-hidden={active ? undefined : true}
      className={active ? "workspace-host workspace-host-active" : "workspace-host"}
      style={{ display: active ? "flex" : "none" }}
    >
      <WorkspaceActiveContext.Provider value={parentActive && active}>
        {children}
      </WorkspaceActiveContext.Provider>
    </div>
  );
}
