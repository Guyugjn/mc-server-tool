/**
 * 数值与时间的展示格式化。
 *
 * 这些函数原来在三个组件里各写了一份 `formatSize`，实现还略有差异——
 * 有的 KB 保留一位小数，有的保留零位。同一个文件在详情面板显示
 * "1.5 KB"、在落地页显示 "2 KB"，用户会以为哪里算错了。
 *
 * 所以统一到这里：一份实现，一处修改，全局一致。
 */

import { t } from "../i18n";

/**
 * 文件大小。
 *
 * 精度规则：
 * - B 与 KB 保留一位小数（这几个量级差得明显，小数有意义）
 * - MB 保留一位小数
 * - GB 保留两位（GB 级别的差异往往在小数点后两位）
 */
export function formatSize(bytes: number): string {
  if (bytes < 1024) return t("size.bytes", { value: bytes });
  if (bytes < 1024 * 1024) {
    return t("size.kb", { value: (bytes / 1024).toFixed(1) });
  }
  if (bytes < 1024 * 1024 * 1024) {
    return t("size.mb", { value: (bytes / 1024 / 1024).toFixed(1) });
  }
  return t("size.gb", { value: (bytes / 1024 / 1024 / 1024).toFixed(2) });
}

/**
 * 把 ISO 时间转成「几分钟前」。
 *
 * 超过一个月就直接显示日期——「37 天前」这种说法不如「2026-09-22」有用，
 * 用户想的是「那是哪次扫描」，不是「过了多久」。
 */
export function formatWhen(iso: string): string {
  const then = Date.parse(iso);
  if (Number.isNaN(then)) return t("time.unknown");

  const diffMs = Date.now() - then;
  const min = Math.floor(diffMs / 60000);

  if (min < 1) return t("time.justNow");
  if (min < 60) return t("time.minutesAgo", { count: min });

  const hours = Math.floor(min / 60);
  if (hours < 24) return t("time.hoursAgo", { count: hours });

  const days = Math.floor(hours / 24);
  if (days < 30) return t("time.daysAgo", { count: days });

  const d = new Date(then);
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  return `${d.getFullYear()}-${mm}-${dd}`;
}
