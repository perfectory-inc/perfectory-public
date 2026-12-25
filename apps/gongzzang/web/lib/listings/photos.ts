/**
 * A listing photo's upload: the platform signs a PUT for the file's SHA-256, size and type, the browser puts the bytes
 * straight to the photo store (no server in between), and the confirm answers the key a listing names in `photos`.
 * The store refuses any other bytes than the signed hash.
 */

import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { components } from "@/lib/api/foundation-listing.generated";

type PhotoUpload = components["schemas"]["PhotoUpload"];
type Photo = components["schemas"]["Photo"];

/** The lowercase hex SHA-256 of `file`'s bytes. */
export async function sha256Hex(file: Blob): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", await file.arrayBuffer());
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** Uploads `file` and answers its key. */
export async function uploadPhoto(file: File): Promise<string> {
  const upload = await apiProxyClient.listingPhotoUpload.postJson<PhotoUpload>({
    json: { sha256: await sha256Hex(file), media_type: file.type, size_bytes: file.size },
  });
  const put = await fetch(upload.url, { method: "PUT", headers: upload.headers, body: file });
  if (!put.ok) throw new Error(`the photo store refused the upload (${put.status})`);
  const photo = await apiProxyClient.listingPhotoConfirm.postJson<Photo>({
    upload_id: upload.upload_id,
  });
  return photo.key;
}
