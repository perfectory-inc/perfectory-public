// Fixture for tools/semgrep/rules/gongzzang-korean-through-messages.yml (`opengrep scan --test`). Not compiled.
import { useTranslations } from "next-intl";

declare const n: number;
declare const address: string;
const t = useTranslations("listings");

// ruleid: gongzzang-korean-through-messages
export const Title = () => <div title="매물">{t("count")}</div>;
// ruleid: gongzzang-korean-through-messages
export const Text = () => <b>매물</b>;
// ruleid: gongzzang-korean-through-messages
export const AfterAValue = () => <i>{n} 개</i>;
// ruleid: gongzzang-korean-through-messages
export const Chosen = () => <u>{n === 0 ? "없음" : t("count")}</u>;
// ok: gongzzang-korean-through-messages
export const Said = () => <u>{t("count")}</u>; // 몇 개인지
// ok: gongzzang-korean-through-messages
/* 매물의 주소에서 산 번지를 뗀다 */
// ok: gongzzang-korean-through-messages
export const town = address.replace(/\s(산\s?)?\d+$/, "");
