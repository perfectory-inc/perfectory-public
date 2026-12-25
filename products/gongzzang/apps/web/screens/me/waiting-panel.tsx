/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, Panel, PanelSection, Result, Skeleton } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useWayOut } from "./way-out";

/** 판이 읽는 동안과, 읽지 못했거나 더는 없을 때의 판. */
export function WaitingPanel({
  title,
  back,
  read,
}: {
  readonly title: string;
  readonly back?: string;
  readonly read: {
    readonly loading: boolean;
    readonly failed: boolean;
    readonly again: () => void;
  };
}): React.ReactElement {
  const t = useTranslations("me.waiting");
  const wayOut = useWayOut(back);
  return (
    <Panel title={title} {...wayOut}>
      <PanelSection>
        {read.loading ? (
          <Skeleton size="block" />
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
          <Result title={t("gone.title")} description={t("gone.what")} />
        )}
      </PanelSection>
    </Panel>
  );
}
