/** @jsxImportSource @perfectory/ui */
import { formatDay, koreaToday } from "@perfectory/korean";
import { List, ListRow, Stack, Text } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { ROUTES } from "@/lib/routes";
import type { TermsToRead } from "@/lib/session/membership-terms";
import { TermsBody } from "../gate/agree";
import { Head } from "../gate/pieces";

/** 약관 하나의 한 판과, 다른 판으로 가는 길. */
export function Terms({
  name,
  versions,
  shown,
}: TermsToRead & { readonly name: "terms" | "privacy" }): React.ReactElement {
  const t = useTranslations("legal");
  const today = koreaToday();
  const now = versions.find(({ effective_from }) => effective_from <= today);
  if (!shown) return <Head title={t(name)} description={t("soon")} />;
  const when =
    shown.terms_id === now?.terms_id ? "now" : shown.effective_from > today ? "next" : "past";
  return (
    <>
      <Head
        title={shown.title}
        description={t(`version.${when}`, { day: formatDay(shown.effective_from) })}
      />
      <TermsBody of={shown} />
      {versions.length > 1 && (
        <Stack gap="8">
          <Text as="h2" typography="body" strong>
            {t("version.others")}
          </Text>
          <List>
            {versions.map((one) => (
              <ListRow
                key={one.terms_id}
                title={t("version.from", { day: formatDay(one.effective_from) })}
                href={`${ROUTES[name]}?of=${one.terms_id}`}
                current={one.terms_id === shown.terms_id}
                {...(one === now && { side: t("version.today") })}
              />
            ))}
          </List>
        </Stack>
      )}
    </>
  );
}
