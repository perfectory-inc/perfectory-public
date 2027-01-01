import { createHmac } from "node:crypto";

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

	// What was read of a received file says what the file says (its text, a person's among it).
	it("never serves what was read of a received file, even when it is stored", async () => {
		if (runtime === undefined) throw new Error("Miniflare did not start");
		const bucket = await runtime.getR2Bucket(BINDING);
		const words = `media/received/words/${HASH}/words.v1/${HASH}.json`;
		await bucket.put(words, "{}", {
			httpMetadata: { contentType: "application/json" },
		});
		for (const method of ["GET", "HEAD"]) {
			expect((await get(words, { method })).status).toBe(404);
		}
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

	it("does not serve a collected original (originals.json names it by the digest of its hash)", async () => {
		if (runtime === undefined) throw new Error("Miniflare did not start");
		const bucket = await runtime.getR2Bucket(BINDING);
		const original = `media/display/sha256/${"9".repeat(64)}.pdf`;
		await bucket.put(original, new Uint8Array([0x25, 0x50, 0x44, 0x46]), {
			httpMetadata: { contentType: "application/pdf" },
		});
		for (const method of ["GET", "HEAD"]) {
			const response = await get(original, { method });
			expect(response.status).toBe(404);
			expect(response.headers.get("cache-control")).toBe("no-store");
		}
	});

	it("serves a document of the display folder only where documents.json names it, and a picture anywhere", async () => {
		if (runtime === undefined) throw new Error("Miniflare did not start");
		const bucket = await runtime.getR2Bucket(BINDING);
		const named = `media/display/sha256/${"8".repeat(64)}.pdf`;
		const unnamed = ["pdf", "hwp", "hwpx"].map((extension) => `media/display/sha256/${HASH}.${extension}`);
		for (const key of [named, ...unnamed]) await bucket.put(key, new Uint8Array([0x25, 0x50, 0x44, 0x46]));
		for (const method of ["GET", "HEAD"]) {
			expect((await get(named, { method })).status).toBe(200);
			expect((await get(KEY, { method })).status).toBe(200);
			for (const key of unnamed) {
				const response = await get(key, { method });
				expect(response.status, key).toBe(404);
				expect(response.headers.get("cache-control")).toBe("no-store");
			}
		}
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

// A customer's listing photo is public only while a published listing names it (its marker, which the listing service puts
// at a publish and deletes at a close), and otherwise opens to a pass the listing service signs; both only at the
// contract's display sizes. The file as it was put is never served: its address answers 404 to everyone but the edge's own
// transformation, whose request names the file's version.
describe("a listing photo", () => {
	const PHOTO = `media/listing-photo/sha256/${HASH}.jpg`;
	const MARKER = `${MEDIA.marked.marker_prefix}${HASH}.jpg`;
	const { widths, fit, formats, metadata } = MEDIA.display;
	const options = (width: number, format = "webp") => `width=${width},fit=${fit},format=${format},metadata=${metadata}`;
	const sized = (named: string) => `${MEDIA.marked.sized_prefix}${named}/${PHOTO}`;
	const SMALL = new Uint8Array([0x52, 0x49, 0x46, 0x46]);
	const PASS_KEY = "a1".repeat(32);
	const inSeconds = (seconds: number) => String(Math.floor(Date.now() / 1000) + seconds);
	const passed = (ends: string, { named = options(400), key = PASS_KEY, photo = PHOTO } = {}) =>
		`${MEDIA.marked.sized_prefix}${named}/${ends}.${createHmac("sha256", key).update(`${ends}/${photo}`).digest("hex")}/${PHOTO}`;

	let runtime: Miniflare | undefined;
	let asked: string[] = [];
	let answer: () => Response;

	beforeEach(async () => {
		asked = [];
		answer = () => new Response(SMALL, { headers: { "Content-Type": "image/webp", "X-Source": "said" } });
		// Stands for Cloudflare's transformation: it reads the source from this Worker, then answers a size of it.
		runtime = await startGateway("parcel", {
			outbound: async (url) => {
				asked.push(url);
				const source = await runtime?.dispatchFetch(url);
				if (source?.status !== 200) return new Response(null, { status: 404 });
				expect(new Uint8Array(await source.arrayBuffer())).toEqual(BYTES);
				return answer();
			},
		});
		const bucket = await runtime.getR2Bucket(BINDING);
		await bucket.put(PHOTO, BYTES, { httpMetadata: { contentType: "image/jpeg" } });
	});

	afterEach(async () => {
		await runtime?.dispose();
	});

	async function get(path: string, init?: Parameters<Miniflare["dispatchFetch"]>[1]) {
		if (runtime === undefined) throw new Error("Miniflare did not start");
		return runtime.dispatchFetch(`https://catalog.example.test/${path}`, init);
	}

	it("is served at a contract size while its marker is there, and made once", async () => {
		expect((await get(sized(options(400)))).status).toBe(404);
		expect(asked).toEqual([]);

		await (await runtime?.getR2Bucket(BINDING))?.put(MARKER, new Uint8Array());
		for (const pass of ["made", "kept"]) {
			const shown = await get(sized(options(400)));
			expect(shown.status, pass).toBe(200);
			expect(shown.headers.get("content-type"), pass).toBe("image/webp");
			expect(shown.headers.get("cache-control"), pass).toBe(MEDIA.marked.cache_control);
			expect(shown.headers.get("x-source"), pass).toBeNull();
			expect(new Uint8Array(await shown.arrayBuffer()), pass).toEqual(SMALL);
		}
		const tag = `"${HASH}.jpg"`;
		const again = await get(sized(options(400)), { headers: { "If-None-Match": tag } });
		expect([again.status, again.headers.get("etag"), again.headers.get("cache-control")]).toEqual([
			304,
			tag,
			MEDIA.marked.cache_control,
		]);
		expect((await get(sized(options(400)), { headers: { "If-None-Match": '"another"' } })).status).toBe(200);
		expect(asked).toHaveLength(1);
		for (const format of formats) {
			for (const width of widths.filter((each) => each <= (format.max_width ?? each))) {
				expect((await get(sized(options(width, format.format)))).status, `${format.format} ${width}`).toBe(200);
			}
		}
	});

	it("never serves its file, whatever the request says it is", async () => {
		const bucket = await runtime?.getR2Bucket(BINDING);
		const marker = await bucket?.put(MARKER, new Uint8Array());
		await bucket?.put(MEDIA.marked.pass_key, PASS_KEY);
		const etag = (await bucket?.head(PHOTO))?.httpEtag ?? "";
		for (const [path, headers] of [
			[PHOTO, {}],
			[PHOTO, { Via: "1.1 image-resizing-proxy", "User-Agent": "Cloudflare-Image-Resizing" }],
			[PHOTO, { "If-None-Match": etag }],
			[`${PHOTO}?version=`, {}],
			[`${PHOTO}?version=null`, {}],
			[`${PHOTO}?version=undefined`, {}],
			[`${PHOTO}?version=${marker?.version}`, {}],
			[MARKER, {}],
			[MEDIA.marked.pass_key, {}],
			["media/listing-photo/pending/u_1", {}],
		] as const) {
			expect((await get(path, { headers })).status, path).toBe(404);
			expect((await get(path, { headers, method: "HEAD" })).status, path).toBe(404);
		}
		// A size nobody may ask for: another width, another format, another option, the metadata kept, a query.
		for (const named of [
			options(401),
			options(1920, "avif"),
			options(400).replace(",metadata=none", ""),
			options(400).replace("metadata=none", "metadata=keep"),
			options(1920, "jpeg"),
			options(400, "png"),
		]) {
			expect((await get(sized(named))).status, named).toBe(404);
		}
		expect((await get(`${sized(options(400))}?x=1`)).status).toBe(404);
		expect(asked).toEqual([]);
	});

	it("opens to a pass at the contract's sizes with no marker there, and the edge keeps none of it", async () => {
		const bucket = await runtime?.getR2Bucket(BINDING);
		await bucket?.put(MEDIA.marked.pass_key, PASS_KEY);
		for (const _ of ["first", "again"]) {
			const shown = await get(passed(inSeconds(900)));
			expect([shown.status, shown.headers.get("content-type"), shown.headers.get("x-source")]).toEqual([200, "image/webp", null]);
			const left = Number(/^private, max-age=(\d+)$/.exec(shown.headers.get("cache-control") ?? "")?.[1]);
			expect(left).toBeGreaterThan(840);
			expect(left).toBeLessThanOrEqual(900);
			expect(new Uint8Array(await shown.arrayBuffer())).toEqual(SMALL);
		}
		expect(asked).toHaveLength(2);
		// A pass as the listing service writes it (its src/photo.rs tests hold the same one).
		const written = "4102444800.6529e2b2f78e2254016c1f8f3de679d0b8ea85a0331cf7af183f72349eb8da8c";
		expect((await get(`${MEDIA.marked.sized_prefix}${options(400)}/${written}/${PHOTO}`)).status).toBe(200);
		// Published, the photo is the same transformation, not another of the month.
		await bucket?.put(MARKER, new Uint8Array());
		expect((await get(sized(options(400)))).status).toBe(200);
		expect([asked.length, new Set(asked).size]).toEqual([4, 1]);
	});

	it("opens to no pass that ended, that is another photo's or that the listing service did not sign", async () => {
		await (await runtime?.getR2Bucket(BINDING))?.put(MEDIA.marked.pass_key, PASS_KEY);
		const ends = inSeconds(900);
		for (const [name, path] of Object.entries({
			ended: passed(inSeconds(-1)),
			"its end moved": passed(ends).replace(ends, inSeconds(1800)),
			"another photo's": passed(ends, { photo: PHOTO.replace(HASH, "b".repeat(64)) }),
			"another key's": passed(ends, { key: "b2".repeat(32) }),
			"no size of the contract": passed(ends, { named: options(401) }),
			"with a query": `${passed(ends)}?x=1`,
		})) {
			expect([name, (await get(path)).status]).toEqual([name, 404]);
		}
		expect(asked).toEqual([]);
	});

	it("opens to no pass while there is no key, nor under one that is not a key", async () => {
		const signed = ["", "null", PASS_KEY].map((key) => passed(inSeconds(900), { key }));
		for (const path of signed) expect((await get(path)).status).toBe(404);
		await runtime?.dispose();
		runtime = await startGateway("parcel");
		const bucket = await runtime.getR2Bucket(BINDING);
		await bucket.put(PHOTO, BYTES);
		await bucket.put(MEDIA.marked.pass_key, "");
		for (const path of signed) expect((await get(path)).status).toBe(503);
	});

	it("is at no address once its file is gone, whoever asks", async () => {
		const bucket = await runtime?.getR2Bucket(BINDING);
		await bucket?.put(MEDIA.marked.pass_key, PASS_KEY);
		await bucket?.put(MARKER, new Uint8Array());
		await bucket?.delete(PHOTO);
		for (const path of [sized(options(400)), passed(inSeconds(900))]) expect((await get(path)).status).toBe(404);
		expect(asked).toEqual([]);
	});

	it("is at no address of it while the closed file names it, though its marker is there", async () => {
		const bucket = await runtime?.getR2Bucket(BINDING);
		await bucket?.put(MARKER, new Uint8Array());
		await bucket?.put(MEDIA.marked.pass_key, PASS_KEY);
		const version = (await bucket?.head(PHOTO))?.version;
		const { object_key, schema_version } = connectionContract.public_closing;
		const none = { lanes: [], documents: {}, case_documents: {} };
		await bucket?.put(object_key, JSON.stringify({ schema_version, revision: 1, files: [HASH], ...none }));
		for (const path of [sized(options(400)), passed(inSeconds(900)), `${PHOTO}?version=${version}`]) {
			const answer = await get(path);
			expect([path, answer.status, answer.headers.get("cache-control")]).toEqual([path, 404, "no-store"]);
		}
		expect(asked).toEqual([]);
	});

	it("answers 502 and keeps nothing when the size was not made", async () => {
		await (await runtime?.getR2Bucket(BINDING))?.put(MARKER, new Uint8Array());
		answer = () => new Response("quota", { status: 429 });
		const failed = await get(sized(options(400)));
		expect([failed.status, failed.headers.get("cache-control")]).toEqual([502, "no-store"]);
		answer = () => new Response(SMALL, { headers: { "Content-Type": "image/webp" } });
		expect((await get(sized(options(400)))).status).toBe(200);
	});
});
