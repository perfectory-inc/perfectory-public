/** @jsxImportSource @perfectory/ui */
import { Stack, Text, TextButton } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { ROUTES } from "@/lib/routes";

/** 누구나 보는 글로 가는 바닥글. 처리방침은 다른 것과 구분되게 굵어요. */
export function LegalLinks({
  apart = true,
}: {
  /** 새 창으로 열어요: 적던 것과 보던 지도가 남아요. */
  readonly apart?: boolean;
}): React.ReactElement {
  const t = useTranslations("legal");
  return (
    <footer>
      <Stack row wrap gap="12">
        {(["terms", "privacy", "company", "sources"] as const).map((name) => (
          <TextButton
            key={name}
            size="caption"
            color="neutral"
            href={ROUTES[name]}
            newWindow={apart}
          >
            {name === "privacy" ? <Text strong>{t(name)}</Text> : t(name)}
          </TextButton>
        ))}
      </Stack>
    </footer>
  );
}
