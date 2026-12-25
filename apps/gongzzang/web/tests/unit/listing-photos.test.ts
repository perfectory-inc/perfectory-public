/**
 * A listing photo's upload: the PUT carries the signed headers to the store, and the key is the confirm's answer.
 */

import { afterEach, describe, expect, it, vi } from "vitest";

const upload = vi.fn();
const confirm = vi.fn();
vi.mock("@/lib/api/api-proxy-client.generated", () => ({
  apiProxyClient: {
    listingPhotoUpload: { postJson: (...args: unknown[]) => upload(...args) },
    listingPhotoConfirm: { postJson: (...args: unknown[]) => confirm(...args) },
  },
}));

import { sha256Hex, uploadPhoto } from "@/lib/listings/photos";

const KEY = `media/listing-photo/sha256/${"a".repeat(64)}.jpg`;

describe("uploadPhoto", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("hashes the bytes, puts them with the signed headers and answers the confirmed key", async () => {
    const file = new File([new Uint8Array([1, 2, 3])], "a.jpg", { type: "image/jpeg" });
    const put = vi.fn(async () => new Response(null, { status: 200 }));
    vi.stubGlobal("fetch", put);
    upload.mockResolvedValue({
      upload_id: "u_1",
      url: "https://store.invalid/put",
      headers: { "x-amz-checksum-sha256": "c" },
      expires_at: "2026-12-20T00:10:00Z",
    });
    confirm.mockResolvedValue({ key: KEY });

    await expect(uploadPhoto(file)).resolves.toBe(KEY);
    expect(upload).toHaveBeenCalledWith({
      json: {
        sha256: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81",
        media_type: "image/jpeg",
        size_bytes: 3,
      },
    });
    expect(put).toHaveBeenCalledWith("https://store.invalid/put", {
      method: "PUT",
      headers: { "x-amz-checksum-sha256": "c" },
      body: file,
    });
    expect(confirm).toHaveBeenCalledWith({ upload_id: "u_1" });
  });

  it("does not confirm an upload the store refused", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(null, { status: 400 })),
    );
    upload.mockResolvedValue({ upload_id: "u_2", url: "https://store.invalid/put", headers: {} });
    confirm.mockReset();

    await expect(uploadPhoto(new File(["x"], "b.png", { type: "image/png" }))).rejects.toThrow();
    expect(confirm).not.toHaveBeenCalled();
  });

  it("is the lowercase hex SHA-256", async () => {
    await expect(sha256Hex(new Blob([]))).resolves.toBe(
      "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    );
  });
});
