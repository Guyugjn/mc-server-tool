import type { ReactNode } from "react";
import type { ClassifyTab } from "../store/app";
import { t } from "../i18n";
import { Output } from "../pages/Output";
import { About } from "../pages/About";
import { ClassifyLogPanel } from "./ClassifyLogPanel";
import { WorkspaceHost } from "./WorkspaceHost";

/** 结果与日志各自占满内容区，切换标签时保留筛选、草稿和滚动位置。 */
export function ClassifyWorkspace({ tab, children }: { tab: ClassifyTab; children: ReactNode }) {
  return (
    <>
      <WorkspaceHost active={tab === "results"}>
        <div role="tabpanel" aria-label={t("classify.tab.results")} className="flex min-h-0 flex-1 flex-col">
          {children}
        </div>
      </WorkspaceHost>
      <WorkspaceHost active={tab === "logs"}>
        <div role="tabpanel" aria-label={t("classify.tab.logs")} className="page-pad flex min-h-0 flex-1 flex-col">
          <ClassifyLogPanel standalone />
        </div>
      </WorkspaceHost>
      {tab === "output" && <Output />}
      {tab === "about" && <About />}
    </>
  );
}
