import { tStatic } from "@/lib/i18n/static";

/** 화면의 틀이 오기 전. 곧 그 자리에 틀이 서므로, 바탕만 두고 화면 읽기에만 말해요. */
export default function Loading() {
  return <main aria-busy="true" aria-label={tStatic("common.loading")} />;
}
