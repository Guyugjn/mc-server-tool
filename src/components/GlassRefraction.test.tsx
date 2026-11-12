import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { GlassRefraction } from "./GlassRefraction";

afterEach(cleanup);

describe("局部折射资源", () => {
  it("提供静态位移滤镜且不包裹正文或接管交互", () => {
    const { container } = render(<GlassRefraction />);
    const svg = container.querySelector("svg")!;
    expect(svg.getAttribute("aria-hidden")).toBe("true");
    expect(svg.getAttribute("focusable")).toBe("false");
    expect(svg.style.pointerEvents).toBe("none");
    expect(svg.getAttribute("width")).toBe("0");
    const filter = svg.querySelector("#liquid-refraction")!;
    expect(filter).not.toBeNull();
    const displacement = filter.querySelector("feDisplacementMap")!;
    expect(displacement.getAttribute("in")).toBe("SourceGraphic");
    expect(Number(displacement.getAttribute("scale"))).toBeGreaterThan(0);
    expect(filter.querySelector("feTurbulence")).not.toBeNull();
    expect(svg.querySelector("animate")).toBeNull();
    expect(container.textContent).toBe("");
  });
});
