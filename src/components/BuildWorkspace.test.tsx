import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { BuildWorkspace, type BuildWorkspaceStep } from "./BuildWorkspace";
import { t } from "../i18n";

const steps: BuildWorkspaceStep[] = [
  { id: "实例", title: "选择实例", state: "done" },
  { id: "分类", title: "分类模组", state: "current" },
  { id: "Java", title: "选择 Java", state: "pending" },
];

afterEach(cleanup);

it("五步均完整呈现状态且不再施加固定最小轨道宽度", () => {
  const 五步: BuildWorkspaceStep[] = [
    { id: "实例", title: "选择客户端实例", state: "done" },
    { id: "分类", title: "分类模组", state: "current" },
    { id: "Java", title: "选择 Java", state: "pending" },
    { id: "配置", title: "配置生成选项", state: "pending" },
    { id: "生成", title: "生成服务端", state: "pending" },
  ];
  const 选择 = vi.fn();
  const { container } = render(<BuildWorkspace steps={五步} activeStep={2} reachableStep={2} onSelect={选择} blockedReason="请完成分类"><section>分类编辑区</section></BuildWorkspace>);
  const 轨道 = container.querySelector<HTMLOListElement>(".build-steps-list")!;
  expect(轨道).not.toBeNull();
  expect(轨道.style.minWidth).toBe("");
  const 格子 = Array.from(轨道.children);
  expect(格子).toHaveLength(5);
  expect(轨道.querySelectorAll(".build-steps-title")).toHaveLength(5);
  expect(轨道.querySelector(".button-group-surface")).toBeNull();
  const 按钮 = 格子.map((格) => 格.querySelector("button")!);
  expect(按钮[0]!.getAttribute("aria-label")).toContain(t("build.status.done"));
  expect(按钮[1]!.getAttribute("aria-label")).toContain(t("build.status.current"));
  expect(按钮[2]!.getAttribute("aria-label")).toContain("未开始");
  expect(按钮[1]!.getAttribute("aria-current")).toBe("step");
  expect(按钮.map((项) => 项.disabled)).toEqual([false, false, true, true, true]);
  按钮[0]!.focus();
  expect(document.activeElement).toBe(按钮[0]);
  fireEvent.click(按钮[0]!);
  fireEvent.click(按钮[2]!);
  expect(选择).toHaveBeenCalledExactlyOnceWith(1);
});

it("帮助默认收起并位于内容滚动区，不再独占侧栏", () => {
  const { container } = render(
    <BuildWorkspace steps={steps} activeStep={2} reachableStep={2} onSelect={vi.fn()} blockedReason="请完成分类" context={<p>实例信息</p>}>
      <section>分类编辑区</section>
    </BuildWorkspace>,
  );
  const details = screen.getByText(t("build.workspace.helpTitle")).closest("details")!;
  expect(details.open).toBe(false);
  expect(details.closest(".build-workspace-scroll")).toBeTruthy();
  expect(container.querySelector(".build-workspace-root")?.getAttribute("data-workspace-layout")).toBe("guide");
  expect(screen.getByText("分类编辑区").compareDocumentPosition(details) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(container.querySelector(".build-context-panel")).toBeNull();
  fireEvent.click(screen.getByText(t("build.workspace.helpTitle")));
  expect(details.open).toBe(true);
});

it("全高分类布局不用生成向导的面板，也不额外挂载帮助", () => {
  const { container } = render(<BuildWorkspace steps={steps} activeStep={2} reachableStep={2} onSelect={vi.fn()}
    blockedReason="请完成分类" fillContent showFooter={false}><section>分类编辑区</section></BuildWorkspace>);
  expect(container.querySelector(".build-workspace-root")?.getAttribute("data-workspace-layout")).toBe("fill");
  expect(screen.queryByText(t("build.workspace.helpTitle"))).toBeNull();
  expect(container.querySelector(".build-workspace-footer")).toBeNull();
});

it("切换阶段回到内容顶部，同阶段重渲染保留滚动位置", () => {
  const props = { steps, reachableStep: 3, onSelect: vi.fn(), blockedReason: "请完成分类" };
  const { container, rerender } = render(<BuildWorkspace {...props} activeStep={2}><section>分类编辑区</section></BuildWorkspace>);
  const scroll = container.querySelector(".build-workspace-scroll") as HTMLDivElement;
  scroll.scrollTop = 500;
  rerender(<BuildWorkspace {...props} activeStep={2}><section>分类编辑区已更新</section></BuildWorkspace>);
  expect(scroll.scrollTop).toBe(500);
  rerender(<BuildWorkspace {...props} activeStep={3}><section>Java编辑区</section></BuildWorkspace>);
  expect(scroll.scrollTop).toBe(0);
});

it("下一步遵守可达阶段并保留明确的阻断说明", () => {
  const onSelect = vi.fn();
  const { rerender } = render(<BuildWorkspace steps={steps} activeStep={2} reachableStep={2} onSelect={onSelect} blockedReason="请完成分类"><section>分类编辑区</section></BuildWorkspace>);
  const next = screen.getByRole("button", { name: new RegExp(t("build.workspace.next", { step: "选择 Java" })) }) as HTMLButtonElement;
  expect(next.disabled).toBe(true);
  expect(next.title).toBe("请完成分类");
  fireEvent.click(next);
  expect(onSelect).not.toHaveBeenCalled();
  rerender(<BuildWorkspace steps={steps} activeStep={2} reachableStep={3} onSelect={onSelect} blockedReason="请完成分类"><section>分类编辑区</section></BuildWorkspace>);
  fireEvent.click(next);
  expect(onSelect).toHaveBeenCalledExactlyOnceWith(3);
});
