import type { Miniflare } from "miniflare";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import connectionContract from "../../../config/r2-connections.contract.json";
import { startGateway, TEST_WORKER_VERSION } from "./miniflare";

// The parcel edge serves content-addressed auction media by its hash path: the URL path is the R2
// key under the lakehouse bucket the lane already binds, the file name is the content hash, so it
// answers public and immutable with no new host. The hash is a synthetic 64-hex value (no real
// object); bytes are a stand-in — the read path never inspects them.
const MEDIA = connectionContract.parcel_media;
const BINDING = MEDIA.r2_binding;
const HASH = "a".repeat(64);
const KEY = `media/display/sha256/${HASH}.jpg`;
const BYTES = new Uint8Array([0xff, 0xd8, 0xff, 0x01]);

describe("the parcel edge serves content-addressed media", () => {
	let runtime: Miniflare | undefined;

	beforeEach(async () => {
		runtime = await startGateway("parcel");
		const bucket = await runtime.getR2Bucket(BINDING);
		await bucket.put(KEY, BYTES, {
			httpMetadata: {
				contentType: "image/jpeg",
				cacheControl: "public, max-age=31536000, immutable",
			},
		});
	});

	afterEach(async () => {
		await runtime?.dispose();
	});

	async function get(
		path: string,
		init?: Parameters<Miniflare["dispatchFetch"]>[1],
	) {
		if (runtime === undefined) throw new Error("Miniflare did not start");
		return runtime.dispatchFetch(`https://catalog.example.test/${path}`, init);
	}

	it("serves a stored blob by its hash path, immutable, with its stored type", async () => {
		const response = await get(KEY);
		expect(response.status).toBe(200);
		expect(response.headers.get("content-type")).toBe("image/jpeg");
		expect(response.headers.get("cache-control")).toBe(
			"public, max-age=31536000, immutable",
		);
		expect(response.headers.get("etag")).not.toBeNull();
		expect(response.headers.get("x-content-type-options")).toBe("nosniff");
		expect(new Uint8Array(await response.arrayBuffer())).toEqual(BYTES);
	});

	// No rendition ladder is served any more; a photo's display sizes are made at the edge
	// from its stored file. A ladder object still in the bucket (until its prefix is deleted) is not served.
	it("serves no rendition path, even one whose object is still stored", async () => {
		if (runtime === undefined) throw new Error("Miniflare did not start");
		const key = `media/rendition/ladder=1/${HASH}/400.avif`;
		const bucket = await runtime.getR2Bucket(BINDING);
		await bucket.put(key, BYTES, {
			httpMetadata: { contentType: "image/avif" },
		});
		expect((await get(key)).status).toBe(404);
	});

	// A BMP or TIFF photo is kept as received under received/ and never served; its PNG
	// display master in display/sha256/ is what the screens read.
	it("never serves a kept source a browser cannot show, even when it is stored", async () => {
		if (runtime === undefined) throw new Error("Miniflare did not start");
		const bucket = await runtime.getR2Bucket(BINDING);
		const kept = `media/received/sha256/${HASH}.bmp`;
		await bucket.put(kept, new Uint8Array([0x42, 0x4d, 0x00]), {
			httpMetadata: { contentType: "image/bmp" },
		});
		expect((await get(kept)).status).toBe(404);
		expect((await get(`media/display/sha256/${HASH}.bmp`)).status).toBe(404);
	});

	// The court's sale-specification PDFs are public (the owner, 2026-11-28).
	it("serves a court document by its hash path", async () => {
		if (runtime === undefined) throw new Error("Miniflare did not start");
		const bucket = await runtime.getR2Bucket(BINDING);
		const document = `media/document/sha256/${HASH}.pdf`;
		await bucket.put(document, new Uint8Array([0x25, 0x50, 0x44, 0x46]), {
			httpMetadata: { contentType: "application/pdf" },
		});
		expect((await get(document)).status).toBe(200);
		expect((await get(`media/document/sha256/${HASH}.jpg`)).status).toBe(404);
	});

	it("does not serve the old media root", async () => {
		expect((await get(`onbid/media/sha256/${HASH}.jpg`)).status).toBe(404);
	});

	it("404s a hash with no stored object", async () => {
		expect(
			(await get(`media/display/sha256/${"b".repeat(64)}.jpg`)).status,
		).toBe(404);
	});

	it("405s a write method on a media path", async () => {
		const response = await get(KEY, { method: "POST" });
		expect(response.status).toBe(405);
		expect(response.headers.get("allow")).toBe("GET, HEAD");
	});

	it("does not treat a malformed media path as media — it falls through to a 404", async () => {
		// A short hash, an unknown extension, and a query string each fail the one hash rule, so they are
		// not served as a blob; the by-PNU lanes do not match the path either, so the answer is 404.
		expect(
			(await get(`media/display/sha256/${"a".repeat(63)}.jpg`)).status,
		).toBe(404);
		expect((await get(`media/display/sha256/${HASH}.svg`)).status).toBe(404);
		expect((await get(`${KEY}?x=1`)).status).toBe(404);
	});
});

it("serves a cached blob again with the Worker version header (cache hits have immutable headers)", async () => {
	// 2026-10-28: the second GET of every photo answered 500 — the cache hit's headers are immutable and
	// the version header was set on them. Production binds version metadata, and so does every test
	// runtime (startGateway).
	const runtime = await startGateway("parcel");
	try {
		const bucket = await runtime.getR2Bucket(BINDING);
		await bucket.put(KEY, BYTES, {
			httpMetadata: { contentType: "image/jpeg" },
		});
		for (const pass of ["miss", "hit"]) {
			const response = await runtime.dispatchFetch(
				`https://catalog.example.test/${KEY}`,
			);
			expect(response.status, pass).toBe(200);
			expect(response.headers.get("foundation-worker-version"), pass).toBe(
				TEST_WORKER_VERSION,
			);
			expect(new Uint8Array(await response.arrayBuffer()), pass).toEqual(BYTES);
		}
	} finally {
		await runtime.dispose();
	}
});

it("the building lane does not serve media (only the parcel edge does)", async () => {
	const runtime = await startGateway("building");
	try {
		const bucket = await runtime.getR2Bucket(BINDING);
		await bucket.put(KEY, BYTES, {
			httpMetadata: { contentType: "image/jpeg" },
		});
		const response = await runtime.dispatchFetch(
			`https://buildings.example.test/${KEY}`,
		);
		expect(response.status).toBe(404);
	} finally {
		await runtime.dispose();
	}
});

// A customer's listing photo is public only while a published listing names it: the listing service puts its marker
// at a publish and deletes it at a close, and the edge serves the photo only while the marker is there, for a short
// time (no purge), checking the marker on a miss of its cache alone.
it("serves a listing photo only while its marker is there, kept a short time", async () => {
	const runtime = await startGateway("parcel");
	try {
		const bucket = await runtime.getR2Bucket(BINDING);
		const photo = `media/listing-photo/sha256/${HASH}.jpg`;
		const marker = `${MEDIA.marked.marker_prefix}${HASH}.jpg`;
		await bucket.put(photo, BYTES, { httpMetadata: { contentType: "image/jpeg" } });
		const get = () => runtime.dispatchFetch(`https://catalog.example.test/${photo}`);

		expect((await get()).status).toBe(404);

		await bucket.put(marker, new Uint8Array());
		const shown = await get();
		expect(shown.status).toBe(200);
		expect(shown.headers.get("cache-control")).toBe(MEDIA.marked.cache_control);
		expect(new Uint8Array(await shown.arrayBuffer())).toEqual(BYTES);

		// The pending upload and the marker itself are never served.
		for (const key of ["media/listing-photo/pending/u_1", marker]) {
			expect((await runtime.dispatchFetch(`https://catalog.example.test/${key}`)).status, key).toBe(404);
		}
	} finally {
		await runtime.dispose();
	}
});
