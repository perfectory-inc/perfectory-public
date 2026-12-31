/** @jsxImportSource @perfectory/ui */
"use client";

import { PlatformError } from "@perfectory/platform";
import {
  Alert,
  Button,
  Form,
  List,
  ListRow,
  MultilineTextField,
  Panel,
  PanelSection,
  Result,
} from "@perfectory/ui";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { usePostPage } from "@/lib/http/post-page";
import findReportWords from "@/lib/i18n/messages/find-report.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { fetchListing, listingPanelKey } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import {
  REPORT_MEMO_MAX,
  REPORT_REASONS,
  type ReportReason,
  reportListing,
} from "@/lib/listings/report";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { API } from "@/lib/routes";
import { useSignedIn } from "@/lib/session/signed-in";

const useTranslations = translationsFrom(findReportWords);

const UUID_LENGTH = 36;
/** 다시 눌러도 같은 답이 오는 거절. */
const FINAL = ["own_listing", "report_waits", "too_many_reports", "no_such_listing"] as const;

/** 매물 신고: 이유를 고르면 다음 쪽이에요. 고른 이유는 주소에 있어서 로그인하고 와도 남아 있어요. */
export default function ReportPanel({ id }: { readonly id: string }): React.ReactElement {
  const listing = id.slice(0, UUID_LENGTH);
  const reason = REPORT_REASONS.find(({ code }) => code === id.slice(UUID_LENGTH + 1));
  return reason ? <Tell listing={listing} reason={reason} /> : <Pick listing={listing} />;
}

/** 로그인하고 지금 주소로 돌아와요. */
function useLogin() {
  const signedIn = useSignedIn();
  const { post } = usePostPage();
  const login = () => {
    const { pathname, search } = window.location;
    post(API.auth.login, { returnTo: `${pathname}${search}` });
  };
  return { signedIn, login };
}

/** 무엇을 신고하는지 한 줄로. */
function useWhich(id: string): string {
  const priceOf = useDealPrice();
  const view = useQuery({
    queryKey: listingPanelKey(id),
    queryFn: ({ signal }) => fetchListing(id, signal),
    staleTime: 60_000,
  }).data;
  if (!view) return "";
  const price = priceOf(view.listing);
  return [price, view.address].filter(Boolean).join(" · ");
}

function Pick({ listing }: { readonly listing: string }) {
  const t = useTranslations("find.report");
  const way = usePanelWay();
  const { push } = usePanelStack();
  const { signedIn, login } = useLogin();
  const pick = (code: ReportReason) => {
    push({ kind: "report", id: `${listing}-${code}`, view: "summary" });
    if (!signedIn) login();
  };
  return (
    <Panel title={t("title")} {...way}>
      <PanelSection look="question" title={t("ask")} description={useWhich(listing)}>
        <List>
          {REPORT_REASONS.map(({ code, label }) => (
            <ListRow key={code} title={label} onPress={() => pick(code)} />
          ))}
        </List>
      </PanelSection>
    </Panel>
  );
}

function Tell({
  listing,
  reason,
}: {
  readonly listing: string;
  readonly reason: (typeof REPORT_REASONS)[number];
}) {
  const t = useTranslations("find.report");
  const way = usePanelWay();
  const { stack, open, truncate } = usePanelStack();
  const { signedIn, login } = useLogin();
  const which = useWhich(listing);
  const [memo, setMemo] = useState("");
  const send = useMutation({
    mutationFn: () => reportListing(listing, { reason: reason.code, memo: memo.trim() || null }),
  });
  const code = send.error instanceof PlatformError ? send.error.code : undefined;
  const refused = FINAL.find((one) => one === code);
  const home = () => {
    const depth = stack.entries.findLastIndex(({ kind }) => kind === "listing") + 1;
    if (depth > 0) truncate(depth);
    else open({ kind: "listing", id: listing, view: "summary" });
  };
  if (send.isSuccess || refused) {
    const said = refused ? (`no.${refused}` as const) : "sent";
    return (
      <Panel
        title={t("title")}
        {...way}
        onBack={home}
        footer={
          <Button block size="l" onPress={home}>
            {t("back")}
          </Button>
        }
      >
        <PanelSection>
          <Result
            failed={refused !== undefined}
            title={t(`${said}.title`)}
            description={t(`${said}.what`)}
          />
        </PanelSection>
      </Panel>
    );
  }
  const other = reason.code === "other";
  return (
    <Form onSubmit={() => (signedIn ? send.mutate() : login())}>
      <Panel
        title={t("title")}
        {...way}
        note={
          send.isError && (
            <Alert color="red" icon="warning" title={t("failed")}>
              {t("failedWhat")}
            </Alert>
          )
        }
        footer={
          <Button block size="l" type="submit" loading={send.isPending}>
            {t("title")}
          </Button>
        }
      >
        <PanelSection look="question" title={reason.label} description={which}>
          <MultilineTextField
            label={t(other ? "otherMemo" : "memo")}
            help={t(other ? "otherHelp" : "memoHelp")}
            value={memo}
            onChange={setMemo}
            maxLength={REPORT_MEMO_MAX}
            {...(other && memo.trim() === "" && { check: t("otherCheck") })}
          />
        </PanelSection>
      </Panel>
    </Form>
  );
}
