/** 자료의 문서와 답을 그 규격에서 지어내요. 규격이 바뀌면 따라 바뀌어요. */

import { readFileSync } from "node:fs";
import { resolve } from "node:path";

/** 지어낸 땅의 번호. */
export const PNU = "9999900101100120003";

const FOUNDATION = resolve(__dirname, "../../../../../platforms/foundation-platform");
const json = (path: string) => JSON.parse(readFileSync(resolve(FOUNDATION, path), "utf8"));
const read = (path: string) => json(`contracts/schema-registry/${path}`);

interface Shape {
  readonly $ref?: string;
  readonly oneOf?: readonly Shape[];
  readonly required?: readonly string[];
  readonly type?: string | readonly string[];
  readonly enum?: readonly unknown[];
  readonly "x-open-enum"?: readonly unknown[];
  readonly pattern?: string;
  readonly properties?: Readonly<Record<string, Shape>>;
  readonly items?: Shape;
}

/** 규격이 모양을 정한 글들. */
const SHAPED: Readonly<Record<string, string>> = {
  "^[0-9]{19}$": PNU,
  "^[0-9]{8}$": "20260101",
  "^[0-9a-f]{64}$": "0".repeat(64),
  "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$":
    "00000000-0000-8000-8000-000000000001",
};

/** 이름으로 정한 칸들의 값. 문서 안의 같은 이름은 모두 이 값이에요. */
type Said = Readonly<Record<string, unknown>>;

function sampleOf(name: string, written: Shape, said: Said): unknown {
  if (name in said) return said[name];
  const shape = shapeOf(written);
  const values = shape.enum ?? shape["x-open-enum"];
  if (values) return values[0];
  const kind = [shape.type].flat().find((each) => each !== "null");
  switch (kind) {
    case "object":
      return Object.fromEntries(
        Object.entries(shape.properties ?? {}).map(([key, of]) => [key, sampleOf(key, of, said)]),
      );
    case "array":
      return [sampleOf(name, shape.items ?? {}, said)];
    case "integer":
    case "number":
      return 1;
    case "boolean":
      return true;
    default:
      if (shape.pattern) return SHAPED[shape.pattern];
      return /(^|_)(at|date|day|on)$/.test(name) ? "2026-12-01" : `합성 ${name}`;
  }
}

/** 자료 API 의 답들의 규격. */
const ANSWERS: Readonly<Record<string, Shape>> = json("generated/openapi/data.v1.json").components
  .schemas;

/** 가리키는 것까지 따라간 모양. 없어도 되는 것(`null`)은 있을 때의 모양이에요. */
function shapeOf(shape: Shape): Shape {
  const there = shape.oneOf?.find(({ type }) => type !== "null");
  if (there) return shapeOf(there);
  const named = shape.$ref && ANSWERS[shape.$ref.split("/").at(-1) ?? ""];
  return named ? shapeOf(named) : shape;
}

/** 자료 API 의 답 하나: 칸마다 값이 있고 목록마다 하나씩 있어요. */
export const answerOf = (name: string, said: Said = {}): unknown =>
  sampleOf("", ANSWERS[name] ?? {}, said);

/** 그 답에서 값이 정해진 몇 가지 가운데 하나인 칸들의 이름. */
export function choicesOf(name: string): readonly string[] {
  const found = new Set<string>();
  const look = (at: string, written: Shape) => {
    const { enum: values, properties = {}, items, ...shape } = shapeOf(written);
    if (values ?? shape["x-open-enum"]) found.add(at);
    for (const [key, of] of Object.entries(properties)) look(key, of);
    if (items) look(at, items);
  };
  look("", ANSWERS[name] ?? {});
  return [...found];
}

/** 그 답의 한 칸 안에 있는 것들의 이름. */
export const partsOf = (name: string, key: string): readonly string[] =>
  Object.keys(shapeOf(ANSWERS[name]?.properties?.[key] ?? {}).properties ?? {});

const mayBeNull = ({ type, oneOf, enum: values }: Shape): boolean =>
  [type].flat().includes("null") ||
  values?.includes(null) === true ||
  oneOf?.some(mayBeNull) === true;

/** `part` 에 적지 않은 칸은 규격대로 비운 것. 규격에 없는 칸이나, 비울 수 없는데 적지 않은 칸은 틀린 시험이에요. */
function filled(part: unknown, written: Shape, at: string): unknown {
  if (part === null) return null;
  const shape = shapeOf(written);
  if (Array.isArray(part)) {
    return part.map((each, n) => filled(each, shape.items ?? {}, `${at}[${n}]`));
  }
  if (typeof part !== "object" || !shape.properties) return part;
  const { properties, required = [] } = shape;
  const unknown = Object.keys(part).filter((key) => !(key in properties));
  if (unknown.length > 0) throw new Error(`${at} has no ${unknown.join(", ")}`);
  const blank = (key: string) => {
    const empty = properties[key] as Shape;
    if (mayBeNull(empty)) return null;
    if (shapeOf(empty).type === "array") return [];
    if (shapeOf(empty).type === "boolean") return false;
    throw new Error(`${at} says no ${key}`);
  };
  return {
    ...Object.fromEntries(required.filter((key) => !(key in part)).map((key) => [key, blank(key)])),
    ...Object.fromEntries(
      Object.entries(part).map(([key, value]) => [
        key,
        filled(value, properties[key] as Shape, `${at}.${key}`),
      ]),
    ),
  };
}

/** 자료 API 의 답 하나: `part` 에 적은 것만 있고 나머지는 비었어요. */
export const filledOf = (name: string, part: unknown): unknown =>
  filled(part, ANSWERS[name] ?? {}, name);

/** `short` 의 지금 판의 문서 하나. */
export function documentOf(short: string, said: Said = {}): Record<string, never> {
  const { subjects } = read("registry.json");
  const { revision } = subjects.find(({ subject }: { subject: string }) =>
    subject.endsWith(`.${short}`),
  );
  const { withheld: _, ...document } = sampleOf(
    "",
    read(`${short}/${revision.major}/${revision.revision}.schema.json`),
    said,
  ) as Record<string, never>;
  return document;
}
