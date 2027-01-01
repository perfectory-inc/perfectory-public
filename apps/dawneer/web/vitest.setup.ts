import { vi } from "vitest";

// Next's router is not there outside Next; a test asks the same `push` where a screen went.
vi.mock("next/navigation", () => {
  const router = { push: vi.fn() };
  return { useRouter: () => router };
});

// The DOM of the tests has none. This one says nothing; a test that has news gives its own.
Object.assign(globalThis, {
  EventSource: class extends EventTarget {
    close() {}
  },
});
