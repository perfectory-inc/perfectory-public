/**
 * A listing photo's upload: the platform signs a PUT for the file's SHA-256, size and type, the browser puts the bytes
 * straight to the photo store (no server in between), and the confirm answers the key a listing names in `photos`.
 * The store refuses any other bytes than the signed hash.
 */

import {
  confirmListingPhoto,
  type PhotoType,
  uploadListingPhoto,
} from "@perfectory/platform/listing";

/** The lowercase hex SHA-256 of `file`'s bytes. */
export async function sha256Hex(file: Blob): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", await file.arrayBuffer());
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** Uploads `file` and answers its key. */
export async function uploadPhoto(file: File): Promise<string> {
  const { data: upload } = await uploadListingPhoto({
    body: {
      sha256: await sha256Hex(file),
      // The service refuses any other type.
      media_type: file.type as PhotoType,
      size_bytes: file.size,
    },
  });
  const put = await fetch(upload.url, { method: "PUT", headers: upload.headers, body: file });
  if (!put.ok) throw new Error(`the photo store refused the upload (${put.status})`);
  const { data: photo } = await confirmListingPhoto({ path: { upload_id: upload.upload_id } });
  return photo.key;
}
