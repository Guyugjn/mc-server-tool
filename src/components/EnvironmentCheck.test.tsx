import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { t } from "../i18n";
import type { SelfCheckReport } from "../lib/types";
import { EnvironmentCheck } from "./EnvironmentCheck";

const state = vi.hoisted(() => ({
  selfCheck: null as SelfCheckReport | null,
  runSelfCheck: vi.fn(async () => {}),
}));

vi.mock("../store/app", () => ({
  useApp: (select: (s: typeof state) => unknown) => select(state),
}));

const mixedReport: SelfCheckReport = {
  all_ok: false,
  items: [
    { id: "network:mcmod", label: "MC百科 · 探活可达", ok: true, detail: "响应正常（200 OK）", advice: null },
    { id: "network:modrinth", label: "Modrinth · 备用端点可达", ok: true, detail: "MCIM 镜像：连接超时；官方备用：响应正常（200 OK）", advice: null },
    { id: "network:minekuai", label: "麦块 · 探活未通过", ok: false, detail: "未发送探活请求：网络客户端尚未就绪", advice: "请重试自检。" },
  ],
};

afterEach(() => {
  cleanup();
  state.selfCheck = null;
  state.runSelfCheck.mockReset();
});

it("并列展示可达、回退和未发送，并说明探活不覆盖服务端下载", () => {
  state.selfCheck = mixedReport;
  render(<EnvironmentCheck />);

  expect(screen.getByText(/不代表生成服务端所需的下载地址均可用/)).toBeTruthy();
  const [mcmod, modrinth, minekuai] = within(screen.getByRole("list", { name: "环境自检结果" })).getAllByRole("listitem");
  expect(mcmod?.textContent).toContain("MC百科 · 探活可达");
  expect(modrinth?.textContent).toContain("备用端点可达");
  expect(modrinth?.textContent).toContain("MCIM 镜像：连接超时");
  expect(minekuai?.textContent).toContain("未发送探活请求");
  expect(screen.getByText(t("ap.check.failedNotice"))).toBeTruthy();
});

it("重新检查期间保留上次结果，并防止重复请求", async () => {
  state.selfCheck = mixedReport;
  let 完成!: () => void;
  const 请求 = new Promise<void>((resolve) => { 完成 = resolve; });
  state.runSelfCheck.mockReturnValueOnce(请求);
  render(<EnvironmentCheck />);

  const rerun = screen.getByRole<HTMLButtonElement>("button", { name: t("ap.check.rerun") });
  fireEvent.click(rerun);
  expect(rerun.disabled).toBe(true);
  fireEvent.click(rerun);
  expect(state.runSelfCheck).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("status").textContent).toContain("暂显示上次结果");
  expect(screen.getByText("MC百科 · 探活可达")).toBeTruthy();

  await act(async () => 完成());
  expect(rerun.disabled).toBe(false);
  expect(screen.queryByRole("status")).toBeNull();
});
