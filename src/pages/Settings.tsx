/** 设置分区内容与按需加载。 */
import { lazy, Suspense, useCallback, useRef, useState, type ComponentType } from "react";
import { BookOpen, ChevronDown } from "lucide-react";
import { useApp, type SettingsTab } from "../store/app";
import { t } from "../i18n";
import { useSettingsTarget } from "./settings/useSettingsTarget";
import "./settings/settings-layout.css";

const loadAboutClassification = () => import("./About").then((module) => ({ default: module.About }));
const loadPanels = {
  sources: () => import("./settings/Sources").then((module) => ({ default: module.SourcesSettings })),
  scan: () => import("./settings/Scan").then((module) => ({ default: module.ScanSettings })),
  overrides: () => import("./settings/Overrides").then((module) => ({ default: module.OverridesSettings })),
  about: () => import("./settings/ProgramAbout").then((module) => ({ default: module.ProgramAbout })),
  paths: () => import("./settings/Paths").then((module) => ({ default: module.PathsSettings })),
  appearance: () => import("./settings/Appearance").then((module) => ({ default: module.AppearanceSettings })),
} satisfies Record<SettingsTab, () => Promise<{ default: ComponentType }>>;

export function Settings() {
  const tab = useApp((s) => s.settingsTab);

  return (
    <div className="settings-scroll min-h-0 flex-1 overflow-auto">
      <div className="page-pad settings-content">
        <SettingsPanel key={tab} tab={tab} />
      </div>
    </div>
  );
}

function SettingsPanel({ tab }: { tab: SettingsTab }) {
  const [Panel] = useState(() => lazy(loadPanels[tab] ?? loadPanels.sources));
  return (
    <Suspense fallback={<div className="settings-group settings-block" role="status">{t("common.loading")}</div>}>
      <div className="settings-sections">
        <Panel />
        {tab === "scan" && <ClassificationHelp />}
      </div>
    </Suspense>
  );
}

function ClassificationHelp() {
  const [opened, setOpened] = useState(false);
  const [AboutClassification] = useState(() => lazy(loadAboutClassification));
  const details = useRef<HTMLDetailsElement>(null);
  const reveal = useCallback(() => {
    if (details.current) details.current.open = true;
    setOpened(true);
  }, []);
  const summary = useSettingsTarget<HTMLElement>("rules", true, reveal);

  return (
    <details ref={details} className="settings-group settings-disclosure settings-guide" onToggle={(event) => {
      if (event.currentTarget.open) setOpened(true);
    }}>
      <summary ref={summary}><BookOpen size={16} aria-hidden />{t("classify.tab.about")}<ChevronDown className="settings-guide-chevron" size={16} aria-hidden /></summary>
      {opened && <Suspense fallback={<div role="status">{t("common.loading")}</div>}><AboutClassification /></Suspense>}
    </details>
  );
}
