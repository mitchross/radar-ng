import { describe, expect, it, vi } from "vitest";
import { createMapOrFallback } from "./mapInit";

describe("createMapOrFallback", () => {
  it("returns the created map without modifying the container", () => {
    const fakeMap = { id: "map-instance" };
    const container = { innerHTML: "" } as unknown as HTMLElement;

    const result = createMapOrFallback(() => fakeMap, container);

    expect(result).toBe(fakeMap);
    expect(container.innerHTML).toBe("");
  });

  it("returns null and renders a WebGL2 fallback when map initialization throws", () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const container = { innerHTML: "" } as unknown as HTMLElement;

    const result = createMapOrFallback(() => {
      throw new Error("WebGL2 is required to display this map.");
    }, container);

    expect(result).toBeNull();
    expect(container.innerHTML).toContain('id="map-fallback"');
    expect(container.innerHTML).toContain("WebGL2");
    expect(container.innerHTML).toContain("graphics acceleration");
    expect(container.innerHTML).toContain("relaunch");
    expect(errorSpy).toHaveBeenCalledOnce();
    errorSpy.mockRestore();
  });
});
