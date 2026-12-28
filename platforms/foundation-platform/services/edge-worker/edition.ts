// The parcel edition in use (r2-connections.contract.json parcel_edition): the one file that names, for everything that
// shows a parcel, the files of the edition it answers from. Shared by the tile and by-PNU Workers, so all of them turn to
// a new edition by the one write that changes it.
import contract from "../../config/r2-connections.contract.json";

const policy = contract.parcel_edition;

export const parcelEditionBinding: string = policy.r2_binding;
/// The answer's header that names its edition: what a probe outside compares.
export const parcelEditionHeader: string = policy.header;

export interface ParcelEdition {
  edition: string;
  /// Each lane's list file, by the lane's name.
  files: Readonly<Record<string, string>>;
}

// The isolate's last good reading, asked again once it is older than the contract's seconds.
let held: ParcelEdition | null = null;
let askedAt = Number.NEGATIVE_INFINITY;

function parsed(body: unknown): ParcelEdition | null {
  if (typeof body !== "object" || body === null) return null;
  const { schema_version: version, edition, files } = body as Record<string, unknown>;
  if (version !== policy.schema_version || typeof edition !== "string" || !/^[\x21-\x7e]+$/.test(edition)) return null;
  if (typeof files !== "object" || files === null) return null;
  if (!Object.values(files).every((key) => typeof key === "string" && key !== "")) return null;
  return { edition, files: files as Record<string, string> };
}

/// The edition in use, or null where no file says one yet: the caller then reads the place it always has. A file that
/// cannot be read leaves the last one that could.
export async function parcelEdition(bucket: unknown): Promise<ParcelEdition | null> {
  const now = Date.now();
  if (now - askedAt < policy.held_seconds * 1000) return held;
  if (typeof bucket !== "object" || bucket === null || !("get" in bucket)) return held;
  try {
    const object = await (bucket as Pick<R2Bucket, "get">).get(policy.object_key);
    if (object !== null && "body" in object) held = parsed(await object.json()) ?? held;
  } catch {
    // Kept as it was.
  }
  askedAt = now;
  return held;
}
