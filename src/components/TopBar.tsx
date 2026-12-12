import { Funnel, Server, SlidersHorizontal, type LucideIcon } from "lucide-react";
import { useApp } from "../store/app";
import { t } from "../i18n";

export function TopBar() {
  const module = useApp((s) => s.module);

  return (
    <header className="app-page-header surface-chrome shrink-0">
      {module === "classify" && <ClassifyBar />}
      {module === "build" && <BuildBar />}
      {module === "settings" && <SettingsBar />}
    </header>
  );
}

function PageHeading({ title, section, icon: Icon }: { title: string; section?: string; icon: LucideIcon }) {
  return (
    <div className="page-heading page-pad-x min-w-0">
      <div className="workspace-page-name">
        <Icon className="workspace-page-icon" size={18} aria-hidden="true" />
        <h1 className="text-page text-ink">{title}</h1>
      </div>
      {section && <span className="page-section-name">{section}</span>}
    </div>
  );
}

function ClassifyBar() {
  return <PageHeading title={t("classify.title")} icon={Funnel} />;
}

function BuildBar() {
  return <PageHeading title={t("sidebar.nav.build")} icon={Server} />;
}

function SettingsBar() {
  const tab = useApp((s) => s.settingsTab);
  return <PageHeading title={t("settings.title")} section={t(`settings.tab.${tab}`)} icon={SlidersHorizontal} />;
}
