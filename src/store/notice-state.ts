import type { Notice } from "../lib/types";

export interface NoticeState {
  notices: Notice[];
  notify: {
    success: (message: string, action?: Notice["action"]) => void;
    warning: (message: string, action?: Notice["action"]) => void;
    error: (message: string, action?: Notice["action"]) => void;
  };
  dismissNotice: (id: number) => void;

  taskWarnings: { key: string; kind: "scan" | "build"; detail: string; outcome: "failed" | "cancelled" | "cancelFailed" }[];
  taskWarningSeen: string[];
  taskWarningDetails: Record<string, string>;
  warnTask: (key: string, kind: "scan" | "build", detail: string, outcome?: "failed" | "cancelled" | "cancelFailed") => void;
  acknowledgeTaskWarning: () => void;
}
