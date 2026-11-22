/** 应用通知适配：基础通知展示不依赖全局状态或桌面通信。 */
import { t } from "../i18n";
import { formatUserError } from "../lib/bridge";
import { useApp } from "../store/app";
import { NoticeStack } from "./ui";

export function AppNotices() {
  const notices = useApp((s) => s.notices);
  const dismissNotice = useApp((s) => s.dismissNotice);
  return <NoticeStack notices={notices} dismissNotice={dismissNotice} onActionError={(error) => {
    useApp.getState().notify.error(t("notice.openFailed", { detail: formatUserError(error) }));
  }} />;
}
