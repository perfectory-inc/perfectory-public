import { createTranslator, type NamespaceKeys, type NestedKeyOf } from "next-intl";
import common from "./ko.json";

declare module "next-intl" {
  interface AppConfig {
    /** 문서에는 글이 없어요: 라이브러리의 `useTranslations` 를 바로 부르면 형 검사에서 걸려요. */
    Messages: Record<never, never>;
  }
}

/** 파일 여럿의 형을 하나로 겹친 것. */
type Together<File> = (File extends unknown ? (file: File) => void : never) extends (
  all: infer All extends object,
) => void
  ? All
  : never;

/** 여러 파일의 글을 하나로. 이름이 같은 묶음은 그 안을 합쳐요. */
export function together<const Files extends readonly object[]>(...files: Files) {
  return files.reduce(joined, {}) as Together<Files[number]>;
}

function joined(all: object, file: object): object {
  const words: Record<string, unknown> = { ...all };
  for (const [name, value] of Object.entries(file)) {
    const had = words[name];
    words[name] = isGroup(had) && isGroup(value) ? joined(had, value) : value;
  }
  return words;
}

/** 지을 때 미리 풀어 둔 글 하나는 배열이에요. */
function isGroup(value: unknown): value is object {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function translationsFrom<const Files extends readonly object[]>(...files: Files) {
  type Words = Together<Files[number]>;
  const messages = together(...files);
  const made = new Map<string | undefined, unknown>();
  return function useTranslations<
    Namespace extends NamespaceKeys<Words, NestedKeyOf<Words>> = never,
  >(namespace?: Namespace) {
    if (!made.has(namespace)) {
      const options = { locale: "ko", messages, namespace, getMessageFallback: unknownWord };
      made.set(namespace, createTranslator(options));
    }
    return made.get(namespace) as ReturnType<typeof createTranslator<Words, Namespace>>;
  };
}

/**
 * 서버가 이 화면보다 먼저 새 값을 말하면 그 값의 글이 없어요. 이름공간과 이름이 그대로 보이는 대신
 * 「알 수 없음」이라 하고, 덧붙이는 설명(`what`·`note`)은 비워요.
 */
function unknownWord({ key }: { key: string }): string {
  const extra = key.split(".").some((part) => part === "what" || part === "note");
  return extra ? "" : common.common.unknown;
}
