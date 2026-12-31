import { act, screen } from "@testing-library/react-native";
import { Text } from "react-native";
import { useInspectReading, type PinnedPoint } from "../../src/components/inspector/Eyedropper";
import { inspectFrame } from "../../src/lib/inspector";
import { useWeatherStore } from "../../src/stores/useWeatherStore";
import { renderWithProviders } from "./helpers";

jest.mock("@maplibre/maplibre-react-native", () => ({}));
jest.mock("../../src/lib/inspector", () => ({
  ...jest.requireActual("../../src/lib/inspector"),
  inspectFrame: jest.fn(),
}));

function Readout({ pin }: { pin: PinnedPoint }) {
  const result = useInspectReading(pin);
  return <Text>{result.readout}</Text>;
}

const read = jest.mocked(inspectFrame);
const answer = { ok: true, value: 0, source: "grid", unit: "dBZ" } as const;
const tick = (ms: number) => act(async () => { await jest.advanceTimersByTimeAsync(ms); });

beforeEach(() => {
  jest.useFakeTimers();
  read.mockReset().mockResolvedValue(answer);
  useWeatherStore.setState({
    activeLayer: "radar", isPlaying: false, currentFrameIndex: 0,
    frames: [1, 2, 3].map(time => ({ time, timestamp: new Date(time * 1000).toISOString(), path: String(time) })),
  });
});
afterEach(() => { jest.useRealTimers(); });

test("a new tap reads immediately, but scrubbing the same pin waits for a settled frame", async () => {
  await renderWithProviders(<Readout pin={{ lat: 42, lon: -85 }} />);
  await tick(1);
  expect(read).toHaveBeenCalledTimes(1);
  expect(screen.getByText("Clear")).toBeOnTheScreen();
  await act(async () => useWeatherStore.setState({ currentFrameIndex: 1 }));
  expect(screen.queryByText("Clear")).toBeNull();
  await tick(250);
  await act(async () => useWeatherStore.setState({ currentFrameIndex: 2 }));
  await tick(250);
  expect(read).toHaveBeenCalledTimes(1);
  await tick(50);
  expect(read).toHaveBeenCalledTimes(2);
});

test("a new tap cancels the old lookup and ignores its late response", async () => {
  let resolve!: (value: typeof answer) => void;
  read.mockImplementationOnce(() => new Promise(done => { resolve = done; }));
  read.mockResolvedValueOnce({ ...answer, value: 15 });
  const old = { measured: jest.fn(), finish: jest.fn() };
  const current = { measured: jest.fn(), finish: jest.fn() };
  const { rerender } = await renderWithProviders(<Readout pin={{ lat: 42, lon: -85, readout: old }} />);
  await tick(1);
  await rerender(<Readout pin={{ lat: 43, lon: -85, readout: current }} />);
  await tick(1);
  expect(read.mock.calls[0][0].signal?.aborted).toBe(true);
  await act(async () => resolve(answer));
  await tick(40);
  expect(old.finish).not.toHaveBeenCalled();
  expect(current.finish).toHaveBeenCalledTimes(1);
  expect(screen.queryByText("Clear")).toBeNull();
});
