import {
  formatTornadoDetail,
  formatTornadoRating,
  tornadoEfColor,
  tornadoHistoryPath,
} from "../../../web/src/shared/tornadoHistory";

const storeState: Record<string, string> = {};
jest.mock("../../src/lib/storage", () => ({
  getString: (k: string, d = "") => storeState[k] ?? d,
  setString: (k: string, v: string) => {
    storeState[k] = v;
  },
}));

import { useWeatherStore } from "../../src/stores/useWeatherStore";

describe("tornado history store & helpers", () => {
  beforeEach(() => {
    for (const k of Object.keys(storeState)) delete storeState[k];
    useWeatherStore.setState({ tornadoHistoryVisible: false, tornadoHistoryMinEf: -1 });
  });

  it("persists visibility and min EF filter in store", () => {
    useWeatherStore.getState().setTornadoHistoryVisible(true);
    useWeatherStore.getState().setTornadoHistoryMinEf(3);

    expect(useWeatherStore.getState().tornadoHistoryVisible).toBe(true);
    expect(useWeatherStore.getState().tornadoHistoryMinEf).toBe(3);
    expect(storeState.tornadoHistoryVisible).toBe("1");
    expect(storeState.tornadoHistoryMinEf).toBe("3");
  });

  it("clamps EF filter to [-1, 5]", () => {
    useWeatherStore.getState().setTornadoHistoryMinEf(99);
    expect(useWeatherStore.getState().tornadoHistoryMinEf).toBe(5);
    useWeatherStore.getState().setTornadoHistoryMinEf(-9);
    expect(useWeatherStore.getState().tornadoHistoryMinEf).toBe(-1);
  });

  it("formats shared ratings, colors, path and detail", () => {
    expect(formatTornadoRating(4, 1974)).toBe("F4");
    expect(formatTornadoRating(4, 2024)).toBe("EF4");
    expect(tornadoEfColor(4)).toBe("#ef4444");
    expect(tornadoHistoryPath([-86.1, 42.1, -85.1, 43.1], 2)).toBe(
      "/api/climate/tornado-tracks?bbox=-86.25,42.00,-85.00,43.25&min_ef=2",
    );
    expect(formatTornadoDetail({ d: "1974-04-03", y: 1974, ef: 4, st: "MI", len: 12.3 }).title).toBe("F4 tornado · MI");
  });
});
