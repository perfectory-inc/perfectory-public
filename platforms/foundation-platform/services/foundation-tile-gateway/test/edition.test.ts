import { afterEach, beforeEach, expect, it, vi } from "vitest";
import connectionContract from "../../../config/r2-connections.contract.json";

const policy = connectionContract.parcel_edition;

/// A bucket that answers `body` for the edition's file, and counts how often it was asked.
function holding(first: string | null) {
  const bucket = {
    body: first,
    asked: 0,
    async get(key: string) {
      expect(key).toBe(policy.object_key);
      bucket.asked += 1;
      const { body } = bucket;
      return body === null ? null : { body, json: async () => JSON.parse(body) };
    },
  };
  return bucket;
}

const file = (edition: string, over: object = {}) =>
  JSON.stringify({ schema_version: policy.schema_version, edition, files: { tiles: "a.json" }, ...over });
const later = () => vi.advanceTimersByTime(policy.held_seconds * 1000);

beforeEach(() => {
  vi.useFakeTimers();
  vi.resetModules();
});
afterEach(() => vi.useRealTimers());

it("is held for the contract's seconds and turns with the file", async () => {
  const { parcelEdition } = await import("@perfectory/edge-worker/edition");
  const bucket = holding(null);
  expect(await parcelEdition(bucket)).toBeNull();
  bucket.body = file("209911-1");
  expect(await parcelEdition(bucket)).toBeNull();
  expect(bucket.asked).toBe(1);
  later();
  expect(await parcelEdition(bucket)).toEqual({ edition: "209911-1", files: { tiles: "a.json" } });
});

it("stays the last one read while the file is gone or is no edition", async () => {
  const { parcelEdition } = await import("@perfectory/edge-worker/edition");
  const bucket = holding(file("209911-1"));
  await parcelEdition(bucket);
  for (const body of [null, "{", "[]", file("209912-1", { schema_version: 2 }), file("a\nb"), file("209912-1", { files: { tiles: 1 } })]) {
    bucket.body = body;
    later();
    expect((await parcelEdition(bucket))?.edition, String(body)).toBe("209911-1");
  }
  bucket.body = file("209912-1");
  later();
  expect((await parcelEdition(bucket))?.edition).toBe("209912-1");
});

it("is none where no bucket is bound", async () => {
  const { parcelEdition } = await import("@perfectory/edge-worker/edition");
  expect(await parcelEdition(undefined)).toBeNull();
});
