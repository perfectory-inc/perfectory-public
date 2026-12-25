import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { startFoundationVectorManifestPolling } from "@/lib/map/foundation-vector-source-refresh";

function show(state: DocumentVisibilityState) {
  vi.spyOn(document, "visibilityState", "get").mockReturnValue(state);
  document.dispatchEvent(new Event("visibilitychange"));
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("asks each interval while shown, nothing while hidden, and at once when shown again", async () => {
  const fetchManifest = vi.fn(async () => ({ manifest: {} }));
  const stop = startFoundationVectorManifestPolling({
    initialManifest: {},
    intervalMs: 60_000,
    startImmediately: false,
    fetchManifest,
    onManifest: () => undefined,
  });
  await vi.advanceTimersByTimeAsync(59_999);
  expect(fetchManifest).toHaveBeenCalledTimes(0);
  await vi.advanceTimersByTimeAsync(1);
  expect(fetchManifest).toHaveBeenCalledTimes(1);

  show("hidden");
  await vi.advanceTimersByTimeAsync(600_000);
  expect(fetchManifest).toHaveBeenCalledTimes(1);

  show("visible");
  await vi.advanceTimersByTimeAsync(0);
  expect(fetchManifest).toHaveBeenCalledTimes(2);
  // One loop goes on from there, not two.
  await vi.advanceTimersByTimeAsync(60_000);
  expect(fetchManifest).toHaveBeenCalledTimes(3);

  stop();
  show("visible");
  await vi.advanceTimersByTimeAsync(60_000);
  expect(fetchManifest).toHaveBeenCalledTimes(3);
});
