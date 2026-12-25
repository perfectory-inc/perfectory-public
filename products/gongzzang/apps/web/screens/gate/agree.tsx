/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConsentAction, ConsentTerms } from "@perfectory/platform/member";
import { Button, Checkbox, Dialog, Divider, Stack, Text, TextButton } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { formatDay } from "@/lib/data/business";

/** 고른 것 가운데 이 행동이 물은 판의 번호. */
export const chosenOf = (terms: ConsentAction, on: ReadonlySet<string>): string[] =>
  [...terms.required, ...terms.offered].map((each) => each.terms_id).filter((id) => on.has(id));

/** 약관의 전문. 글이 길면 창 안에서 움직여요. */
export function TermsText({
  of: terms,
  onClose,
}: {
  readonly of: ConsentTerms | null;
  readonly onClose: () => void;
}): React.ReactElement {
  const t = useTranslations("gate.terms");
  return (
    <Dialog
      open={terms !== null}
      onClose={onClose}
      title={terms?.title ?? ""}
      footer={
        <Button block size="l" onPress={onClose}>
          {t("close")}
        </Button>
      }
    >
      {terms && (
        <Stack gap="16">
          <Text typography="caption" color="tertiary">
            {t("from", { day: formatDay(terms.effective_from) })}
          </Text>
          <Text as="p" typography="body-small" color="secondary" lines>
            {terms.body}
          </Text>
        </Stack>
      )}
    </Dialog>
  );
}

/**
 * 한 행동이 묻는 판들. 필수는 한 번에 고를 수 있고, 선택은 고르지 않은 채로 보여요. 받는 곳과 거부할 권리는 법이 동의
 * 앞에 보이라고 한 것이라 전문에 넣어 두지 않아요.
 */
export function Agree({
  terms,
  on,
  onChange,
}: {
  readonly terms: ConsentAction;
  readonly on: ReadonlySet<string>;
  readonly onChange: (on: ReadonlySet<string>) => void;
}): React.ReactElement {
  const t = useTranslations("gate.terms");
  const [reading, setReading] = useState<ConsentTerms | null>(null);
  const { required, offered } = terms;
  const many = required.length > 1;
  const all = required.every(({ terms_id }) => on.has(terms_id));
  const set = (versions: readonly ConsentTerms[], given: boolean) => {
    const next = new Set(on);
    for (const { terms_id } of versions) given ? next.add(terms_id) : next.delete(terms_id);
    onChange(next);
  };
  const row = (version: ConsentTerms, must: boolean) => (
    <Stack key={version.terms_id} gap="4">
      <Stack row between align="center">
        <Checkbox
          label={t(must ? "required" : "optional", { title: version.title })}
          checked={on.has(version.terms_id)}
          onChange={(given) => set([version], given)}
          {...(must && !many && !all && { check: t("check") })}
        />
        <TextButton
          size="caption"
          color="neutral"
          underline
          title={t("bodyOf", { title: version.title })}
          onPress={() => setReading(version)}
        >
          {t("body")}
        </TextButton>
      </Stack>
      {version.recipients.map((recipient) => (
        <Text key={recipient.recipient_id} as="p" typography="caption" color="tertiary">
          {t("recipient", {
            name: recipient.name,
            purpose: recipient.purpose,
            items: recipient.items.join(", "),
            retention: recipient.retention,
          })}
        </Text>
      ))}
      {!must && (
        <Text as="p" typography="caption" color="tertiary">
          {[version.refusal_right, version.refusal_consequence].filter(Boolean).join(" ")}
        </Text>
      )}
    </Stack>
  );
  return (
    <Stack gap="16">
      {many && (
        <>
          <Checkbox
            label={t("all")}
            checked={all}
            onChange={(given) => set(required, given)}
            {...(!all && { check: t("check") })}
          />
          <Divider>{t("each")}</Divider>
        </>
      )}
      {required.map((version) => row(version, true))}
      {offered.map((version) => row(version, false))}
      <TermsText of={reading} onClose={() => setReading(null)} />
    </Stack>
  );
}
