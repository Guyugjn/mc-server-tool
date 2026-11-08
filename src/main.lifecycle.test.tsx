/** 桌面窗口应在初始配置与可见首屏准备后显示，而不是第一张默认骨架画完就显示。 */
import { afterEach, expect, it, vi } from "vitest";
import { waitFor } from "@testing-library/react";
import { useApp } from "./store/app";
import { readFileSync } from "node:fs";

const 桌面 = vi.hoisted(() => ({ 显示: vi.fn(async () => {}), 打点: vi.fn(async () => {}), 渲染: vi.fn() }));
vi.mock("react-dom/client", () => ({ createRoot: () => ({ render: 桌面.渲染 }) }));
vi.mock("./App", () => ({ default: () => null }));
vi.mock("./lib/bridge", async (original) => ({ ...(await original<typeof import("./lib/bridge")>()), IN_TAURI: true, reportFrontendReady: 桌面.打点 }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({ show: 桌面.显示 }) }));

afterEach(() => { vi.unstubAllGlobals(); document.documentElement.removeAttribute("data-booting"); document.body.innerHTML = ""; });

it("默认骨架期间不show，就绪双帧后show，再解除首屏动效隔离且不重复订阅", async () => {
  document.body.innerHTML = '<div id="root"></div>';
  document.documentElement.setAttribute("data-booting", "");
  useApp.setState({ loadingConfig: true });
  const 帧: FrameRequestCallback[] = [];
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { 帧.push(callback); return 帧.length; });
  await import("./main");
  expect(桌面.渲染).toHaveBeenCalledTimes(1);
  expect(桌面.显示).not.toHaveBeenCalled();
  expect(帧).toHaveLength(0);

  useApp.setState({ loadingConfig: false });
  expect(帧).toHaveLength(1);
  帧.shift()!(0);
  expect(桌面.显示).not.toHaveBeenCalled();
  帧.shift()!(16);
  await waitFor(() => expect(桌面.显示).toHaveBeenCalledTimes(1));
  expect(document.documentElement.hasAttribute("data-booting")).toBe(true);
  帧.shift()!(32);
  expect(document.documentElement.hasAttribute("data-booting")).toBe(false);
  useApp.setState({ loadingConfig: true });
  useApp.setState({ loadingConfig: false });
  expect(帧).toHaveLength(0);
  expect(桌面.显示).toHaveBeenCalledTimes(1);
  expect(桌面.打点).toHaveBeenCalledTimes(1);
  expect(readFileSync("index.html", "utf8")).toContain('class="light panel-glass" data-booting');
});
