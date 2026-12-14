import { t } from "../i18n";

/** 等距机架与浮空方块，所有明暗面跟随当前皮肤。 */
export function LauncherScene({ className = "" }: { className?: string }) {
  return (
    <svg className={`launcher-scene ${className}`} viewBox="0 0 280 180" fill="none" aria-hidden="true" focusable="false">
      <path d="M20 110 144 48l120 60-124 62z" className="terrain-shadow" />
      <path d="M34 103 144 48l108 54-110 55z" className="terrain-top" />
      <path d="m34 103 108 54v10L34 113z" className="terrain-side" />
      <path d="m142 157 110-55v10l-110 55z" className="terrain-front" />
      <path d="m52 104 92-46 88 44-90 45z" className="terrain-detail" opacity=".12" />
      <path d="m88 105 60-30 60 30-60 30z" className="terrain-shadow" />
      {[54, 27, 0].map((y) => (
        <g key={y} transform={`translate(0 ${y})`}>
          <path d="m91 34 54-27 54 27-54 27z" className="rack-lid" />
          <path d="m91 34 54 27v22L91 56z" className="rack-face" />
          <path d="m145 61 54-27v22l-54 27z" className="rack-side" />
          <path d="m91 34 54 27 54-27" stroke="white" strokeOpacity=".55" />
          <path d="m99 45 5 2.5v6L99 51z" className="rack-light" />
          <path d="m113 53 23 11.5v3L113 56z" className="rack-light" opacity=".58" />
          <path d="M154 63v10m6-13v10m6-13v10m6-13v10" stroke="currentColor" strokeOpacity=".19" strokeWidth="2" />
        </g>
      ))}
      <path d="m124 33 21-10 21 10-21 11z" className="rack-face" opacity=".52" />
      <path d="m134 33 11-5 11 5-11 6z" className="rack-light" />
      <g className="rack-block">
        <path d="m43 76 20-10 20 10-20 10zM211 63l14-7 14 7-14 7z" className="rack-lid" />
        <path d="m43 76 20 10v21L43 97zM211 63l14 7v15l-14-7z" className="rack-face" />
        <path d="m63 86 20-10v21l-20 10zM225 70l14-7v15l-14 7z" className="rack-side" />
      </g>
      <path d="m61 44 7-3.5 7 3.5-7 3.5zM212 114l7-3.5 7 3.5-7 3.5zM211 29l5-2.5 5 2.5-5 2.5z" className="terrain-detail" />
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
