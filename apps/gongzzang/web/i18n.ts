import { getRequestConfig } from "next-intl/server";
import type { ParcelWords } from "./features/parcel/facts/words";
import { words } from "./lib/i18n/words";

export default getRequestConfig(async () => ({ locale: "ko", messages: words }));

// 없는 글의 이름을 쓰거나 쓰는 글을 지우면 형 검사에서 걸려요.
declare module "next-intl" {
  interface AppConfig {
    Messages: typeof words & { parcel: ParcelWords };
  }
}
