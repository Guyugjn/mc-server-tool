import { t } from "../i18n";

/** 本地矢量地形，不依赖图片下载或字体图标。 */
export function LauncherScene({ className = "" }: { className?: string }) {
  return (
    <svg className={`launcher-scene ${className}`} viewBox="0 0 280 180" fill="none" aria-hidden="true" focusable="false">
      <ellipse cx="142" cy="156" rx="105" ry="12" className="terrain-shadow" />
      <path d="m38 94 78-39 93 46-78 40z" className="terrain-top" />
      <path d="m38 94 93 47v25l-93-47z" className="terrain-side" />
      <path d="m131 141 78-40v25l-78 40z" className="terrain-front" />
      <path d="m116 55 38-19 56 28-38 19z" className="terrain-top" />
      <path d="m116 55 56 28v37l-56-28z" className="terrain-side" />
      <path d="m172 83 38-19v37l-38 19z" className="terrain-front" />
      <path d="m68 80 29-15 39 20-29 15z" className="terrain-grass" />
      <path d="m68 80 39 20v9L68 89z" className="terrain-grass-side" />
      <path d="m107 100 29-15v9l-29 15z" className="terrain-grass-front" />
      <path d="m144 34 13-7 13 7v39l-13 7-13-7z" className="terrain-trunk" />
      <path d="m115 24 42-21 42 21-42 22z" className="terrain-leaf-top" />
      <path d="m115 24 42 22v32l-42-21z" className="terrain-leaf-side" />
      <path d="m157 46 42-22v33l-42 21z" className="terrain-leaf-front" />
      <path d="m214 113 15-8 15 8-15 8z" className="terrain-top" />
      <path d="m214 113 15 8v14l-15-8z" className="terrain-side" />
      <path d="m229 121 15-8v14l-15 8z" className="terrain-front" />
      <path d="m49 51 5-3 5 3-5 3zM229 61l4-2 4 2-4 2z" className="terrain-detail" />
    </svg>
  );
}

export function LauncherEmptyState({ title, description }: { title: string; description: string }) {
  return (
    <div className="launcher-empty-state">
      <LauncherScene />
      <div className="launcher-empty-copy">
        <span className="launcher-eyebrow">{t("launcher.workspace")}</span>
        <p className="text-title font-semibold">{title}</p>
        <p className="text-meta">{description}</p>
      </div>
    </div>
  );
}
