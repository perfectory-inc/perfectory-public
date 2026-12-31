// The Workers' three doors in one AWS Lambda function beside the work store (infra/aws/by-pnu-function.tf), which the
// front asks by its address (payload format 2.0). The answers are the Workers' own (index.ts); what the edge gives a
// Worker comes from here: its bucket's reads by S3, and the colo's cache by a small one each instance keeps.
import { gunzipSync } from "node:zlib";
import { AwsClient } from "aws4fetch";
import connectionContract from "../../../config/r2-connections.contract.json";
import type { fetchByPnu, OWN } from "./index";

/// A lane's bundle (`scripts/build-function.mjs`): it answers every path under its own first two words.
interface Door {
  OWN: typeof OWN;
  fetchByPnu: typeof fetchByPnu;
}

interface Asked {
  rawPath: string;
  rawQueryString: string;
  headers: Record<string, string>;
  requestContext: { http: { method: string } };
}

interface Answered {
  statusCode: number;
  headers: Record<string, string>;
  body: string;
  isBase64Encoded: true;
}

const policy = connectionContract.parcel_by_pnu_gateway;

/// The work store, read as a Worker reads its bucket: a file or a part of it, and `null` where there is none.
function workStore(): Pick<R2Bucket, "get"> {
  const { AWS_ACCESS_KEY_ID = "", AWS_SECRET_ACCESS_KEY = "", AWS_SESSION_TOKEN = "", AWS_REGION = "", WORK_BUCKET } = process.env;
  const signer = new AwsClient({
    accessKeyId: AWS_ACCESS_KEY_ID,
    secretAccessKey: AWS_SECRET_ACCESS_KEY,
    sessionToken: AWS_SESSION_TOKEN,
    region: AWS_REGION,
    service: "s3",
    // A read is tried again by packs.ts, under the request's one deadline.
    retries: 0,
  });
  return {
    async get(key: string, options?: { range?: Headers | { offset: number; length: number } }) {
      const range = options?.range;
      const part = range === undefined || range instanceof Headers ? range?.get("Range") : `bytes=${range.offset}-${range.offset + range.length - 1}`;
      const answer = await signer.fetch(
        `https://${WORK_BUCKET}.s3.${AWS_REGION}.amazonaws.com/${key}`,
        part ? { headers: { Range: part } } : {},
      );
      if (!answer.ok) {
        // Read out, so its connection is used again.
        await answer.arrayBuffer();
        if (answer.status === 404) return null;
        throw new Error(`S3 answered ${answer.status}`);
      }
      const size = answer.headers.get("Content-Range")?.split("/")[1] ?? answer.headers.get("Content-Length");
      return Object.assign(answer, { size: Number(size), etag: answer.headers.get("ETag")?.replaceAll('"', "") });
    },
  } as unknown as Pick<R2Bucket, "get">;
}

const KEPT_BYTES = 32 * 1024 * 1024;

/// The colo's cache where there is no colo: what this instance keeps, each answer for its max-age. It starts again when
/// it is full: what it held is one read of the store away.
function instanceCache() {
  const kept = new Map<string, { body: ArrayBuffer; headers: Headers; until: number }>();
  let bytes = 0;
  return {
    async match(url: string): Promise<Response | undefined> {
      const found = kept.get(url);
      return found !== undefined && Date.now() < found.until ? new Response(found.body, { headers: found.headers }) : undefined;
    },
    async put(url: string, answer: Response): Promise<void> {
      const seconds = Number(/max-age=(\d+)/.exec(answer.headers.get("Cache-Control") ?? "")?.[1] ?? 0);
      const body = await answer.arrayBuffer();
      if (bytes + body.byteLength > KEPT_BYTES) {
        kept.clear();
        bytes = 0;
      }
      bytes += body.byteLength;
      kept.set(url, { body, headers: answer.headers, until: Date.now() + seconds * 1000 });
    },
  };
}

export function handlerOf(doors: readonly Door[]) {
  Object.assign(globalThis, { caches: { default: instanceCache() } });
  // No visitor is counted here: the front counts them before it asks.
  const env = {
    [policy.r2_binding]: workStore(),
    [policy.allowed_origins_binding]: connectionContract.browser_origins.origins.join(","),
    [connectionContract.public_closing.file_required_binding]: "true",
  };
  return async ({ rawPath, rawQueryString, headers: said, requestContext }: Asked): Promise<Answered> => {
    const door = doors.find(({ OWN: { prefix } }) => prefix.split("/")[2] === rawPath.split("/")[2]);
    if (door === undefined) return { statusCode: 404, headers: {}, body: "", isBase64Encoded: true };
    const url = `https://${policy.public_hostname}${rawPath}${rawQueryString === "" ? "" : `?${rawQueryString}`}`;
    const after: Promise<unknown>[] = [];
    const answer = await door.fetchByPnu(new Request(url, { method: requestContext.http.method, headers: said }), env, {
      waitUntil: (work: Promise<unknown>) => after.push(work),
    } as unknown as ExecutionContext);
    const headers: Record<string, string> = Object.fromEntries(answer.headers);
    let body = Buffer.from(await answer.arrayBuffer());
    // The address writes the length of what it sends itself.
    delete headers["content-length"];
    // A document is stored compressed. Cloudflare opens it for a client that cannot read that, and here nobody else does.
    if (!/\bgzip\b/.test(said["accept-encoding"] ?? "") && headers["content-encoding"] !== undefined) {
      if (body.length > 0) body = gunzipSync(body);
      delete headers["content-encoding"];
      headers.etag = `W/${headers.etag}`;
    }
    // An instance is stopped between two requests, so what a Worker does after its answer is done before it.
    await Promise.allSettled(after);
    return { statusCode: answer.status, headers, body: body.toString("base64"), isBase64Encoded: true };
  };
}
