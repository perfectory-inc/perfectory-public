/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, Panel, PanelSection, Result, Skeleton } from "@perfectory/ui";
import frameWords from "@/lib/i18n/messages/frame.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { isNotMember, JoinInstead } from "./join-first";

const useTranslations = translationsFrom(frameWords);

type Wait = {
  readonly loading: boolean;
  readonly failed: boolean;
  readonly again: () => void;
  readonly error?: unknown;
};

/** 질의 하나를 기다리는 것으로. 답이 없어도, 없다고 말해도 되는지를 아직 모르면(`unsure`) 더 기다려요. */
export const waitOn = (
  read: {
    isPending: boolean;
    isError: boolean;
    refetch: () => unknown;
    error?: unknown;
  },
  unsure = false,
): Wait => ({
  loading: read.isPending || unsure,
  failed: read.isError,
  again: () => void read.refetch(),
  error: read.error,
});

/** 판이 읽는 동안과, 읽지 못했거나 볼 것이 없을 때의 판. */
export function WaitingPanel({
  title,
  way,
  read,
  none,
}: {
  readonly title: string;
  readonly way: { readonly onBack?: () => void; readonly onClose?: () => void };
  readonly read: Wait;
  /** 볼 것이 없을 때의 말. */
  readonly none?: { readonly title: string; readonly what: string };
}): React.ReactElement {
  const t = useTranslations("frame.waiting");
  return (
    <Panel title={title} {...way}>
      <PanelSection>
        {read.loading ? (
          <Skeleton size="block" />
        ) : isNotMember(read.error) ? (
          <JoinInstead />
        ) : read.failed ? (
          <Result
            failed
            title={t("failed")}
            action={
              <Button size="s" color="neutral" variant="weak" onPress={read.again}>
                {t("reload")}
              </Button>
            }
          />
        ) : (
          <Result
            title={none?.title ?? t("gone.title")}
            description={none?.what ?? t("gone.what")}
          />
        )}
      </PanelSection>
    </Panel>
  );
}
