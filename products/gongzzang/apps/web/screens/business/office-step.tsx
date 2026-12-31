/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, List, ListRow, Stack, TextField } from "@perfectory/ui";
import { useState } from "react";
import businessWords from "@/lib/i18n/messages/business.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { type ClaimCall, NotSent } from "./person-step";
import { StepPanel } from "./step-panel";

const useTranslations = translationsFrom(businessWords);

/** 중개사무소: 대표가 등록번호와 자기 이름으로 인증해요. 직원은 초대 링크로 들어와요. */
export function OfficeStep({
  claim,
  onBack,
}: {
  readonly claim: ClaimCall;
  readonly onBack: () => void;
}): React.ReactElement {
  const t = useTranslations("business.office");
  const [number, setNumber] = useState("");
  const [name, setName] = useState("");
  return (
    <StepPanel
      at={2}
      question={t("title")}
      description={t("what")}
      onSubmit={() =>
        claim.mutate(async () => ({
          kind: "brokerage",
          registration_number: number.trim(),
          representative_name: name.trim(),
        }))
      }
      note={claim.error && <NotSent of={claim.error} />}
      footer={
        <>
          <Button size="l" color="neutral" variant="weak" onPress={onBack}>
            {t("back")}
          </Button>
          <Button block size="l" type="submit" loading={claim.isPending}>
            {t("submit")}
          </Button>
        </>
      }
      aside={{
        title: t("staff"),
        narrow: "below",
        children: (
          <List look="plain">
            <ListRow icon="person" title={t("staffWho")} note={t("staffWhat")} />
          </List>
        ),
      }}
    >
      <Stack gap="16">
        <TextField
          size="l"
          label={t("number")}
          help={t("numberHelp")}
          maxLength={50}
          value={number}
          onChange={setNumber}
          required
        />
        <TextField
          size="l"
          label={t("name")}
          help={t("nameHelp")}
          maxLength={50}
          value={name}
          onChange={setName}
          required
        />
      </Stack>
    </StepPanel>
  );
}
