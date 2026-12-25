import { vi } from "vitest";

// Next's router is not there outside Next; a test asks the same `push` where a screen went.
vi.mock("next/navigation", () => {
  const router = { push: vi.fn() };
  return { useRouter: () => router };
});
