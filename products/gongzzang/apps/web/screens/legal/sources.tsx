/** @jsxImportSource @perfectory/ui */
import { Stack, Text, TextButton } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import institutions from "@/lib/data-sources.json";
import { Head } from "../gate/pieces";

/** 자료를 낸 기관과 그 자료의 이름. 목록은 자료를 받는 선언에서 만들어져요(`scripts/catalog/render-public-data-catalog.py`). */
export function Sources(): React.ReactElement {
  const t = useTranslations("legal");
  return (
    <>
      <Head title={t("sources")} description={t("madeOf")} />
      {institutions.map(({ institution, sites }) => (
        <Stack key={institution} as="section" gap="8">
          <Text as="h2" typography="body" strong>
            {institution}
          </Text>
          {sites.map(({ site, datasets }) => (
            <Stack key={site}>
              <TextButton size="caption" href={`https://www.${site}`} newWindow>
                {site}
              </TextButton>
              <Text as="p" typography="body-small" color="secondary">
                {datasets.join(", ")}
              </Text>
            </Stack>
          ))}
        </Stack>
      ))}
    </>
  );
}
