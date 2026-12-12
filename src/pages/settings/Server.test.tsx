import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { ServerSettings } from "./Server";
import { useApp } from "../../store/app";
import type { Config } from "../../lib/types";
import jvmPolicy from "../../lib/jvm-policy.json";
import { t } from "../../i18n";

vi.mock("../../lib/bridge", () => ({ IN_TAURI: false }));

const 原状态 = useApp.getState();

function 创建配置(开启 = true): Config {
  return {
    server: {
      jvm: { xms: "512M", xmx: "2G", use_preset: 开启, extra_args: ["-D消息=中文 测试服"] },
      properties: {
        port: 25565, max_players: 20, view_distance: 10, simulation_distance: 10,
        motd: "中文服务器", online_mode: true,
      },
    },
  } as Config;
}

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
  useApp.setState({
    config: 创建配置(),
    patchConfig: vi.fn(async (修改) => {
      const 配置 = structuredClone(useApp.getState().config!);
      修改(配置);
      useApp.setState({ config: 配置 });
    }),
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useApp.setState(原状态, true);
});

describe("服务端资源镜像设置", () => {
  it("已保存的直连偏好不会被缺省值覆盖", () => {
    const 初始配置 = 创建配置();
    初始配置.server.installer_mirror = false;
    useApp.setState({ config: 初始配置 });
    render(<ServerSettings />);
    expect(screen.getByRole("switch", { name: "优先使用下载镜像" }).getAttribute("aria-checked")).toBe("false");
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
  });

  it("缺省优先镜像；显式启停只改变镜像字段", async () => {
    render(<ServerSettings />);
    const 开关 = screen.getByRole("switch", { name: "优先使用下载镜像" });
    expect(开关.getAttribute("aria-checked")).toBe("true");
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
    for (const 启用 of [false, true]) {
      await act(async () => { fireEvent.click(开关); });
      expect(开关.getAttribute("aria-checked")).toBe(String(启用));
      expect(useApp.getState().config?.server).toEqual({ ...创建配置().server, installer_mirror: 启用 });
    }
  });
});

describe("JVM收集器选择与完整参数展示", () => {
  it("配置字段与可见标签关联，并按 JVM 和服务器属性分组", () => {
    render(<ServerSettings />);
    const xms = screen.getByRole("textbox", { name: t("srv.jvm.xms") });
    const port = screen.getByRole("spinbutton", { name: t("srv.props.port") });
    expect(screen.getByRole("region", { name: t("srv.jvm.title") }).contains(xms)).toBe(true);
    expect(screen.getByRole("region", { name: t("srv.props.title") }).contains(port)).toBe(true);
    expect(screen.getByRole("textbox", { name: t("srv.extra.title") })).toBeTruthy();
  });

  it("实际展示完整共享清单，不省略，不因读取配置自动保存", () => {
    const { container } = render(<ServerSettings />);
    expect(jvmPolicy.g1gc_args).toEqual(["-XX:+UseG1GC"]);
    expect(Array.from(container.querySelectorAll("code"), (项) => 项.textContent))
      .toEqual(jvmPolicy.g1gc_args);
    expect(screen.getByRole("heading", { name: "G1GC 选择" })).toBeTruthy();
    expect(screen.getByRole("switch", { name: "显式选择 G1GC" }).getAttribute("aria-checked"))
      .toBe("true");
    expect(container.textContent).not.toMatch(/25\s*项|…|优化参数|调优预设/);
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
  });

  it("旧false开关不显示任何标准参数且保留堆与中文追加参数", async () => {
    useApp.setState({ config: 创建配置(false) });
    const { container } = render(<ServerSettings />);
    expect(container.querySelectorAll("code")).toHaveLength(0);
    expect(screen.getByDisplayValue("512M")).toBeTruthy();
    expect(screen.getByDisplayValue("2G")).toBeTruthy();
    expect(screen.getByDisplayValue("-D消息=中文 测试服")).toBeTruthy();
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
    await act(async () => { fireEvent.click(screen.getByRole("switch", { name: "显式选择 G1GC" })); });
    expect(useApp.getState().config?.server.jvm).toEqual(创建配置(true).server.jvm);
    expect(Array.from(container.querySelectorAll("code"), (项) => 项.textContent))
      .toEqual(jvmPolicy.g1gc_args);
    await act(async () => { fireEvent.click(screen.getByRole("switch", { name: "显式选择 G1GC" })); });
    expect(useApp.getState().config?.server.jvm).toEqual(创建配置(false).server.jvm);
    expect(container.querySelectorAll("code")).toHaveLength(0);
  });

  it("堆字段编辑只更新对应值，保留开关与用户追加", async () => {
    render(<ServerSettings />);
    await act(async () => { fireEvent.change(screen.getByDisplayValue("512M"), { target: { value: "1G" } }); });
    await act(async () => { fireEvent.change(screen.getByDisplayValue("2G"), { target: { value: "4G" } }); });
    expect(useApp.getState().config?.server.jvm).toEqual({
      ...创建配置().server.jvm, xms: "1G", xmx: "4G",
    });
    expect(useApp.getState().config?.server.properties).toEqual(创建配置().server.properties);
  });

  it("追加参数逐行保留中文与内部空格，空行草稿不被吞掉", async () => {
    render(<ServerSettings />);
    const 输入 = screen.getByDisplayValue("-D消息=中文 测试服") as HTMLTextAreaElement;
    await act(async () => { fireEvent.change(输入, { target: { value: "-D消息=中文 测试服\n" } }); });
    expect(输入.value).toBe("-D消息=中文 测试服\n");
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
    await act(async () => { fireEvent.change(输入, { target: { value: "  -D消息=欢迎 中文玩家  \n\n -Xmx3G \n" } }); });
    expect(useApp.getState().config?.server.jvm.extra_args).toEqual(["-D消息=欢迎 中文玩家", "-Xmx3G"]);
    expect(useApp.getState().config?.server.jvm.use_preset).toBe(true);
    await act(async () => { fireEvent.change(输入, { target: { value: "\n  \n" } }); });
    expect(useApp.getState().config?.server.jvm.extra_args).toEqual([]);
    expect(输入.value).toBe("\n  \n");
  });

  it("外部恢复配置会同步追加参数输入，但不自行再次写回", async () => {
    render(<ServerSettings />);
    const 输入 = screen.getByDisplayValue("-D消息=中文 测试服") as HTMLTextAreaElement;
    await act(async () => { useApp.setState({ config: {
      ...创建配置(), server: { ...创建配置().server, jvm: { ...创建配置().server.jvm, extra_args: ["-D消息=恢复值"] } },
    } }); });
    expect(输入.value).toBe("-D消息=恢复值");
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
  });
});

describe("COR-9B579：端口输入的边界", () => {
  const 端口 = () => screen.getByRole("spinbutton", { name: t("srv.props.port") }) as HTMLInputElement;

  it("清空端口只清输入框，不会把 0 写进配置", async () => {
    render(<ServerSettings />);
    await act(async () => { fireEvent.change(端口(), { target: { value: "" } }); });
    expect(端口().value).toBe("");
    expect(useApp.getState().config?.server.properties.port).toBe(25565);
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
  });

  it("越界端口在输入时就被夹到 65535，失焦后的显示与配置一致", async () => {
    render(<ServerSettings />);
    await act(async () => { fireEvent.change(端口(), { target: { value: "70000" } }); });
    expect(useApp.getState().config?.server.properties.port).toBe(65535);
    await act(async () => { fireEvent.blur(端口()); });
    expect(端口().value).toBe("65535");
    expect(useApp.getState().config?.server.properties.port).toBe(65535);
  });

  it("空端口失焦后按区间下界落成 1，而不是 0", async () => {
    render(<ServerSettings />);
    await act(async () => { fireEvent.change(端口(), { target: { value: "" } }); });
    await act(async () => { fireEvent.blur(端口()); });
    expect(端口().value).toBe("1");
    expect(useApp.getState().config?.server.properties.port).toBe(1);
  });

  it("合法端口照常落盘，其他数字字段清空也不再写 0", async () => {
    render(<ServerSettings />);
    await act(async () => { fireEvent.change(端口(), { target: { value: "25577" } }); });
    expect(useApp.getState().config?.server.properties.port).toBe(25577);
    const 上限人数 = screen.getByRole("spinbutton", { name: t("srv.props.maxPlayers") }) as HTMLInputElement;
    await act(async () => { fireEvent.change(上限人数, { target: { value: "" } }); });
    expect(useApp.getState().config?.server.properties.max_players).toBe(20);
  });

  it("非法数字草稿不会污染接下来的合法 MOTD 保存", () => {
    render(<ServerSettings />);
    const 人数 = screen.getByRole("spinbutton", { name: t("srv.props.maxPlayers") }) as HTMLInputElement;
    const 视距 = screen.getByRole("spinbutton", { name: t("srv.props.viewDistance") }) as HTMLInputElement;
    const 模拟距离 = screen.getByRole("spinbutton", { name: t("srv.props.simDistance") }) as HTMLInputElement;
    for (const [输入, 非法值] of [[端口(), "25565.5"], [人数, "-1"], [视距, "4294967296"], [模拟距离, "9.5"]] as const) {
      const 原值 = 输入.value;
      fireEvent.change(输入, { target: { value: 非法值 } });
      expect(输入.value).toBe(非法值);
      fireEvent.blur(输入);
      expect(输入.value).toBe(原值);
    }
    expect(useApp.getState().patchConfig).not.toHaveBeenCalled();
    fireEvent.change(screen.getByRole("textbox", { name: t("srv.props.motd") }), { target: { value: "新的中文说明" } });
    expect(useApp.getState().patchConfig).toHaveBeenCalledTimes(1);
    expect(useApp.getState().config?.server.properties).toEqual({ ...创建配置().server.properties, motd: "新的中文说明" });
  });
});
