// Which edition a door answers from (contract serving_edition): one file names the list each door reads, so a number
// means the same parcel at every door, and all of them change when that file does. Shared by every gateway.
import contract from "../../../config/r2-connections.contract.json";
import { heldFile } from "./held-file";

export const editionPolicy = contract.serving_edition;

export interface Edition {
  name: string;
  /// The R2 key of each door's list, by the names of the contract's `files`.
  files: Readonly<Record<string, string>>;
  /// The file as it was read.
  text: string;
}

/// The name goes out in a header.
const NAME = /^[0-9A-Za-z._-]{1,100}$/;

function parsed(text: string): Edition | null {
  const file = JSON.parse(text) as Record<string, unknown> | null;
  if (file === null) return null;
  const { schema_version: schema, edition: name, files } = file;
  if (
    schema !== editionPolicy.schema_version ||
    typeof name !== "string" ||
    !NAME.test(name) ||
    typeof files !== "object" ||
    files === null ||
    !Object.values(files).every((key) => typeof key === "string" && key !== "")
  ) {
    throw new Error("the edition file is not one this Worker reads");
  }
  return { name, files: files as Record<string, string>, text };
}

export const edition = heldFile("edition", editionPolicy.hold_seconds, parsed);
