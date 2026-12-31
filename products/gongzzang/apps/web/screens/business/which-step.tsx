/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, List, ListRow, RadioCards } from "@perfectory/ui";
import businessWords from "@/lib/i18n/messages/business.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { StepPanel } from "./step-panel";

const useTranslations = translationsFrom(businessWords);

export type Kind = "business" | "brokerage";

/** 사업자인지 중개사무소인지. */
export function WhichStep({
  kind,
  onChange,
  onNext,
}: {
  readonly kind: Kind | undefined;
  readonly onChange: (kind: Kind) => void;
  readonly onNext: () => void;
}): React.ReactElement {
  const t = useTranslations("business.which");
  const office = kind === "brokerage";
  return (
    <StepPanel
      at={1}
      question={t("title")}
      description={t("what")}
      onSubmit={onNext}
      footer={
        <Button block size="l" type="submit">
          {t("next")}
        </Button>
      }
      aside={{
        title: t("need"),
        narrow: "below",
        children: (
          <List look="plain">
            {office ? (
              <>
                <ListRow icon="document" title={t("officeNumber")} />
                <ListRow icon="person" title={t("officeName")} />
              </>
            ) : (
              <>
                <ListRow icon="document" title={t("certificate")} note={t("certificateNote")} />
                <ListRow icon="person" title={t("self")} note={t("selfNote")} />
              </>
            )}
          </List>
        ),
      }}
    >
      <RadioCards<Kind>
        label={t("title")}
        value={kind}
        onChange={onChange}
        {...(!kind && { check: t("check") })}
        items={[
          { value: "business", label: t("business"), note: t("businessNote"), icon: "factory" },
          { value: "brokerage", label: t("brokerage"), note: t("brokerageNote"), icon: "person" },
        ]}
      />
      {office && <Alert>{t("invited")}</Alert>}
    </StepPanel>
  );
}
