import { useApp } from "../store/app";
import { loaderLabel } from "../lib/types";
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

function PageHeading({ title, subtitle }: { title: string; subtitle?: string }) {
  return (
    <div className="page-heading page-pad-x min-w-0">
      <h1 className="text-page text-ink">{title}</h1>
      {subtitle && <p className="truncate text-meta leading-5 text-ink-muted" title={subtitle}>{subtitle}</p>}
    </div>
  );
}

function ClassifyBar() {
  return <PageHeading title={t("classify.title")} />;
}

function BuildBar() {
  const clientInstance = useApp((s) => s.clientInstance);
  const building = useApp((s) => s.building);
  const buildResult = useApp((s) => s.buildResult);

  const subtitle = (() => {
    if (building) return t("build.building");
    if (buildResult) return t("build.doneTitle");
    if (clientInstance) {
      return t("build.summary.instance", {
        loader: loaderLabel(clientInstance.loader),
        version: clientInstance.game_version ?? t("build.gameVersionUnknown"),
        mods: clientInstance.mods_count,
      });
    }
    return t("build.section.pickDesc");
  })();

  return <PageHeading title={t("sidebar.nav.build")} subtitle={subtitle} />;
}

function SettingsBar() {
  return <PageHeading title={t("settings.title")} />;
}
