import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CurseForgeCredentials } from "./CurseForgeCredentials";
import * as api from "../lib/bridge";

vi.mock("../lib/bridge", () => ({
  IN_TAURI: true,
  formatUserError: String,
  getCurseForgeCredentialStatus: vi.fn(),
  setCurseForgeCredential: vi.fn(),
  clearCurseForgeCredential: vi.fn(),
  setCurseForgeScanConsent: vi.fn(),
}));
vi.mock("../i18n", async (importOriginal) => ({
  ...await importOriginal<typeof import("../i18n")>(),
  t: (key: string) => key,
}));

const FIXTURE = "only-test-fixture-not-a-real-key";
const input = () => screen.getByLabelText("src.credential.label") as HTMLInputElement;
const saveButton = () => screen.getByRole("button", { name: "src.credential.save" });
const removeButton = () => screen.getByRole("button", { name: "src.credential.remove" });

beforeEach(() => {
  vi.mocked(api.setCurseForgeScanConsent).mockReset().mockImplementation(async (allowed) => ({ configured: true, scan_allowed: allowed }));
  vi.mocked(api.getCurseForgeCredentialStatus).mockReset().mockResolvedValue({ configured: true, scan_allowed: false });
  vi.mocked(api.setCurseForgeCredential).mockReset().mockResolvedValue({ configured: true, scan_allowed: false });
  vi.mocked(api.clearCurseForgeCredential).mockReset().mockResolvedValue({ configured: false, scan_allowed: false });
});
afterEach(cleanup);

describe("CurseForge 本机凭据", () => {
  it("停用旧明文，仅允许用户显式移除后重新设置", async () => {
    const oldStatus = { configured: false, scan_allowed: false, legacy_present: true, storage_supported: true };
    vi.mocked(api.getCurseForgeCredentialStatus).mockResolvedValue(oldStatus);
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.legacyNotice");
    expect(input().disabled).toBe(true);
    expect((saveButton() as HTMLButtonElement).disabled).toBe(true);
    expect((removeButton() as HTMLButtonElement).disabled).toBe(false);
    expect(api.clearCurseForgeCredential).not.toHaveBeenCalled();
    // 横幅内必须直接给出可点的清理入口，用户不必自己去找下面的「移除」。
    fireEvent.click(screen.getByRole("button", { name: "src.credential.legacyRemove" }));
    await screen.findByText("src.credential.removed");
    expect(screen.queryByText("src.credential.legacyNotice")).toBeNull();
    expect(input().disabled).toBe(false);
  });

  it("不支持安全存储的平台不允许提交密钥", async () => {
    const unsupported = { configured: false, scan_allowed: false, storage_supported: false };
    vi.mocked(api.getCurseForgeCredentialStatus).mockResolvedValue(unsupported);
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.unsupported");
    expect(input().disabled).toBe(true);
    expect((saveButton() as HTMLButtonElement).disabled).toBe(true);
    expect(api.setCurseForgeCredential).not.toHaveBeenCalled();
  });

  it("只读状态不回显旧密钥，采用密码输入且禁止自动填充", async () => {
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.configured");
    expect(api.getCurseForgeCredentialStatus).toHaveBeenCalledOnce();
    expect(input().type).toBe("password");
    expect(input().value).toBe("");
    expect(input().autocomplete).toBe("off");
    expect(screen.getByText("src.credential.notice")).toBeTruthy();
  });

  it("扫描必须另行同意，允许和撤销只传布尔值，不取回密钥", async () => {
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.configured");
    const consent = screen.getByRole("checkbox", { name: "src.credential.scanLabel" });
    expect(consent.getAttribute("aria-checked")).toBe("false");
    expect(api.setCurseForgeScanConsent).not.toHaveBeenCalled();
    fireEvent.click(consent);
    await waitFor(() => expect(consent.getAttribute("aria-checked")).toBe("true"));
    fireEvent.click(consent);
    await waitFor(() => expect(consent.getAttribute("aria-checked")).toBe("false"));
    expect(vi.mocked(api.setCurseForgeScanConsent).mock.calls).toEqual([[true], [false]]);
    expect(api.setCurseForgeCredential).not.toHaveBeenCalled();
    expect(input().value).toBe("");
  });

  it("撤销失败不伪装已撤销，也不展示后端原文", async () => {
    vi.mocked(api.getCurseForgeCredentialStatus).mockResolvedValue({ configured: true, scan_allowed: true });
    vi.mocked(api.setCurseForgeScanConsent).mockRejectedValue(new Error(FIXTURE));
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.configured");
    const consent = screen.getByRole("checkbox", { name: "src.credential.scanLabel" });
    fireEvent.click(consent);
    await screen.findByText("src.credential.scanFailed");
    expect(consent.getAttribute("aria-checked")).toBe("true");
    expect(document.body.textContent).not.toContain(FIXTURE);
  });

  it("保存只提交新值，完成后只展示状态且输入框清空", async () => {
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.configured");
    fireEvent.change(input(), { target: { value: FIXTURE } });
    fireEvent.click(saveButton());
    await screen.findByText("src.credential.saved");
    expect(api.setCurseForgeCredential).toHaveBeenCalledExactlyOnceWith(FIXTURE);
    expect(input().value).toBe("");
    expect(document.body.textContent).not.toContain(FIXTURE);
  });

  it.each(["short", "test-fixture contains spaces", "不合法的中文测试密钥内容"])("拒绝非法输入 %s 且不调用保存", async (value) => {
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.configured");
    fireEvent.change(input(), { target: { value } });
    fireEvent.click(saveButton());
    expect(screen.getByRole("alert").textContent).toBe("src.credential.invalid");
    expect(api.setCurseForgeCredential).not.toHaveBeenCalled();
  });

  it("保存失败也清空输入且不显示可能含秘密的后端错误", async () => {
    vi.mocked(api.setCurseForgeCredential).mockRejectedValue(new Error(`测试错误含 ${FIXTURE}`));
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.configured");
    fireEvent.change(input(), { target: { value: FIXTURE } });
    fireEvent.click(saveButton());
    await screen.findByText("src.credential.saveFailed");
    expect(input().value).toBe("");
    expect(document.body.textContent).not.toContain(FIXTURE);
  });

  it("在途只提交一次，禁用输入和删除", async () => {
    let resolve!: (value: { configured: boolean; scan_allowed: boolean }) => void;
    vi.mocked(api.setCurseForgeCredential).mockReturnValue(new Promise((done) => { resolve = done; }));
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.configured");
    fireEvent.change(input(), { target: { value: FIXTURE } });
    fireEvent.keyDown(input(), { key: "Enter" });
    fireEvent.keyDown(input(), { key: "Enter" });
    expect(api.setCurseForgeCredential).toHaveBeenCalledOnce();
    expect(input().disabled).toBe(true);
    expect((removeButton() as HTMLButtonElement).disabled).toBe(true);
    await act(async () => { resolve({ configured: true, scan_allowed: false }); });
    await screen.findByText("src.credential.saved");
  });

  it("删除清空草稿，不把凭据交给常规配置", async () => {
    render(<CurseForgeCredentials />);
    await screen.findByText("src.credential.configured");
    fireEvent.change(input(), { target: { value: FIXTURE } });
    fireEvent.click(removeButton());
    await screen.findByText("src.credential.removed");
    expect(api.clearCurseForgeCredential).toHaveBeenCalledExactlyOnceWith();
    expect(input().value).toBe("");
    expect(screen.getByText("src.credential.missing")).toBeTruthy();
    expect(api.setCurseForgeCredential).not.toHaveBeenCalled();
  });

  it("状态读取失败仍可移除损坏凭据并可重试", async () => {
    vi.mocked(api.getCurseForgeCredentialStatus).mockRejectedValueOnce(new Error(FIXTURE));
    render(<CurseForgeCredentials />);
    await waitFor(() => expect(api.getCurseForgeCredentialStatus).toHaveBeenCalledOnce());
    const retry = await screen.findByRole("button", { name: "src.credential.retry" });
    expect((removeButton() as HTMLButtonElement).disabled).toBe(false);
    expect(document.body.textContent).not.toContain(FIXTURE);
    fireEvent.click(retry);
    await screen.findByText("src.credential.configured");
  });

  it("过期的状态读取不能覆盖新保存结果", async () => {
    let finishRead!: (value: { configured: boolean; scan_allowed: boolean }) => void;
    vi.mocked(api.getCurseForgeCredentialStatus).mockReturnValue(new Promise((resolve) => { finishRead = resolve; }));
    render(<CurseForgeCredentials />);
    fireEvent.change(input(), { target: { value: FIXTURE } });
    fireEvent.click(saveButton());
    await screen.findByText("src.credential.saved");
    await act(async () => { finishRead({ configured: false, scan_allowed: false }); });
    expect(screen.getByText("src.credential.configured")).toBeTruthy();
    expect(screen.queryByText("src.credential.missing")).toBeNull();
  });
});
