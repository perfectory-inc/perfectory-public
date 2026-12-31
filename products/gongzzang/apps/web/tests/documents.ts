/** 자료의 문서를 그 규격에서 지어내요: 칸마다 값이 있고 목록마다 하나씩 있어요. 규격의 판이 오르면 따라 올라가요. */

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { PNU } from "./selling";

const REGISTRY = resolve(
  __dirname,
  "../../../../../platforms/foundation-platform/contracts/schema-registry",
);
const read = (path: string) => JSON.parse(readFileSync(resolve(REGISTRY, path), "utf8"));

interface Shape {
  readonly type?: string | readonly string[];
  readonly enum?: readonly unknown[];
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

function sampleOf(name: string, shape: Shape, said: Said): unknown {
  if (name in said) return said[name];
  if (shape.enum) return shape.enum[0];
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
