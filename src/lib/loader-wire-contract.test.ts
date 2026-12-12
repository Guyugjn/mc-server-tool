import { expect, it } from "vitest";
import loaderWireContract from "./loader-wire-contract.json";
import type { Loader } from "./types";
import { LOADER_LABEL } from "./ui-meta";

it("每个共享加载器协议值都在实际界面标签表中且没有额外键", () => {
  expect(Object.keys(LOADER_LABEL).sort()).toEqual([...loaderWireContract].sort());
  for (const key of loaderWireContract) {
    expect(LOADER_LABEL[key as Loader]()).not.toBe("");
  }
});
