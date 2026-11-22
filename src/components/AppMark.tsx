import appIcon from "../assets/app-icon.png";

/** 与窗口标题栏共用的应用标记，不作为可点击控件。 */
export function AppMark({ size = 36 }: { size?: number }) {
  return <img src={appIcon} alt="" aria-hidden="true" draggable={false}
    width={size} height={size} className="app-mark block shrink-0 object-contain" />;
}
