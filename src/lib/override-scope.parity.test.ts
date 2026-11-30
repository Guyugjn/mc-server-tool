import { describe, expect, it } from "vitest";
import parity from "../../crates/triage-config/tests/fixtures/override_parity.json";
import { overrideRecordKey, resolveOverride } from "./override-scope";
import type { ModProfile, OverrideEntry } from "./types";

interface ParityCase {
  name: string;
  entries: OverrideEntry[];
  profile: { mod_id: string; version: string; loader: string; file_sha256: string | null };
  expected_record_key: string;
}

/**
 * 与 Rust `crates/triage-config/tests/override_parity.rs` 共用同一份夹具。
 * 两侧任何一侧改动「文件 > 版本+加载器 > 全版本」的优先级，这组用例都会红。
 */
describe("改判优先级前后端对表", () => {
  const cases = (parity as { cases: ParityCase[] }).cases;

  it("夹具非空且每个用例两侧给出同一 record_key", () => {
    expect(cases.length).toBeGreaterThan(0);
    for (const testCase of cases) {
      const profile = testCase.profile as unknown as ModProfile;
      const resolved = resolveOverride(testCase.entries, profile);
      expect(resolved, `用例 ${testCase.name} 应有生效改判`).toBeDefined();
      expect(overrideRecordKey(resolved!), `用例 ${testCase.name} 的 TS 解析结果与夹具不一致`)
        .toBe(testCase.expected_record_key);
    }
  });
});
