import personal from "../../../../config/personal-data.contract.json";
import { fnv1a32 } from "./packs";

const FROM = [...personal.fold.from];
const TO = [...personal.fold.to];
const WRITTEN_MANY_WAYS = new RegExp(`[${personal.fold.from}]`, "gu");
/// The contract's shapes of a resident number, without the masked ones: one whose digits are hidden says nobody's. A firm's
/// number is written the same way, and its second half may start with 0; a person's never does.
const RESIDENT = personal.numbers
  .filter((number) => number.name === "resident")
  .map((number) => new RegExp(number.shape.replace("{mask}", "").replace("[0-9]{7}", "[1-9][0-9]{6}")));
/// A day of birth and seven digits with anything else between them or before: a mask may miss it, a door does not.
RESIDENT.push(/(?:^|[^0-9])[0-9]{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])[^0-9A-Za-z]{0,3}[1-9][0-9]{6}(?:[^0-9]|$)/);

/// Names the rule, so that no answer another rule let out is served from a copy.
export const RULE = fnv1a32(RESIDENT.map((shape) => shape.source).join("\n")).toString(16);

/// Whether a served document (its gzip member) says all thirteen digits of a resident number.
export async function saysWholeNumber(member: Uint8Array): Promise<boolean> {
  const said = await new Response(new Blob([member]).stream().pipeThrough(new DecompressionStream("gzip"))).text();
  const text = said
    // A file's digest is no person's number, whatever digits stand together in it.
    .replace(/[0-9a-f]{40,}/g, " ")
    .replace(/\\[nrt]/g, " ")
    .replace(WRITTEN_MANY_WAYS, (letter) => TO[FROM.indexOf(letter)] ?? letter);
  return RESIDENT.some((shape) => shape.test(text));
}
