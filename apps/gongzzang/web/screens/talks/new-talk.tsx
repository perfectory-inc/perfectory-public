/** @jsxImportSource @perfectory/ui */
"use client";

import { startConversation } from "@perfectory/platform/member";
import { organizationNoticeOptions } from "@perfectory/platform/member/query";
import {
  Alert,
  Button,
  ChatBubbles,
  MultilineTextField,
  Panel,
  PressCard,
  Stack,
} from "@perfectory/ui";
import { Read, useRead } from "@perfectory/ui/read";
import { TALK_LIMITS } from "@perfectory/ui/talk";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter, useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useRef } from "react";
import { notDone } from "@/lib/api/not-done";
import { refusalOf } from "@/lib/api/refusal";
import { useAside } from "@/lib/aside";
import { talkOfQuery } from "@/lib/data/talks";
import { TALKS_KEY } from "@/lib/data/talks-key";
import { wordOf } from "@/lib/i18n/word-of";
import { useKeptText } from "@/lib/kept-text";
import { kindOf, type ListingView, listingQuery } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { lotOf } from "@/lib/listings/said";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { ROUTES } from "@/lib/routes";
import { ReadPanel } from "../frame/read-panel";
import { Inquiry } from "../inquiry";
import { useWayOut } from "../me/way-out";
import { Lines, Photo } from "./about";

const nothing = () => {};
const none = () => undefined;

/** `/me/contact/new?listing=`: 매물을 올린 쪽에 처음 보내는 글. 나누던 대화가 있으면 그 대화가 열려요. */
export function NewTalk(): React.ReactElement {
  const t = useTranslations("talks.new");
  const router = useRouter();
  const way = useWayOut(undefined, ROUTES.me.contact);
  const id = useSearchParams().get("listing");
  const listing = useRead(id ? listingQuery(id) : null);
  const had = useRead(id ? talkOfQuery(id) : null);
  const there = had.match({ waiting: none, lost: none, read: (talk) => talk?.conversation_id });
  useEffect(() => {
    if (there) router.replace(ROUTES.me.talk(there) as Route);
  }, [there, router]);
  // 나누던 대화가 있으면 그리로 가는 동안에도 기다려요.
  const read = there ? Read.waiting : Read.all({ listing, had }).map(({ listing }) => listing);
  return (
    <ReadPanel
      title={t("title")}
      way={way}
      read={read}
      none={{ title: t("none"), what: t("noneWhat") }}
    >
      {(view) => <First key={id} view={view} way={way} />}
    </ReadPanel>
  );
}

function First({
  view,
  way,
}: {
  readonly view: ListingView;
  readonly way: ReturnType<typeof useWayOut>;
}) {
  const t = useTranslations("talks");
  const words = useTranslations("listings.values");
  const router = useRouter();
  const client = useQueryClient();
  const { open } = usePanelStack();
  const priceOf = useDealPrice();
  const { listing, address, organization_id } = view;
  const { listing_id } = listing;
  const kept = `gongzzang:talk:new:${listing_id}` as const;
  const [text, setText] = useKeptText(kept, t("talk.hello"));
  // 답을 못 받아 다시 보내도 대화와 글은 하나예요.
  const key = useRef({ text: "", key: "" });
  const brokered = listing.transaction_method === "brokerage";
  const office = useAside(
    useRead(
      brokered && organization_id ? organizationNoticeOptions({ path: { organization_id } }) : null,
    ),
    "office",
  )?.name;
  const send = useMutation({
    mutationFn: async (said: string) => {
      if (key.current.text !== said) key.current = { text: said, key: crypto.randomUUID() };
      const headers = { "Idempotency-Key": key.current.key };
      return (await startConversation({ body: { listing_id, text: said }, headers })).data;
    },
    onSuccess: ({ conversation_id }) => {
      sessionStorage.removeItem(kept);
      void client.invalidateQueries({ queryKey: TALKS_KEY });
      router.replace(ROUTES.me.talk(conversation_id) as Route);
    },
    // 다른 창에서 시작한 대화가 있으면 그리로 가요.
    onError: () => void client.invalidateQueries({ queryKey: talkOfQuery(listing_id).queryKey }),
  });
  const role = t(`role.${brokered ? "brokerage" : "business"}`);
  const who = office ?? role;
  const what = [address && lotOf(address), words(kindOf(listing))].filter(Boolean).join(" ");
  return (
    <Panel
      label={t("talk.of", { who })}
      title={who}
      {...way}
      note={
        send.error ? (
          <div role="alert">
            <NotStarted of={send.error} />
          </div>
        ) : (
          <Stack row wrap gap="8">
            {asksOf(listing).map((ask) => {
              const words = t(`first.${ask}`);
              return (
                <Button
                  key={ask}
                  size="s"
                  variant="weak"
                  onPress={() =>
                    text.includes(words) ||
                    setText(`${text} ${words}`.trim().slice(0, TALK_LIMITS.text))
                  }
                >
                  {words}
                </Button>
              );
            })}
          </Stack>
        )
      }
      footer={
        <MultilineTextField
          label={t("talk.write")}
          value={text}
          onChange={setText}
          maxLength={TALK_LIMITS.text}
          onSend={() => send.isPending || send.mutate(text.trim())}
        />
      }
    >
      <ChatBubbles
        who={who}
        items={
          send.isPending
            ? [{ id: "first", text: send.variables, when: "", mine: true, state: "sending" }]
            : []
        }
        onResend={nothing}
        none={t("talk.helloHint")}
        about={
          <PressCard
            flat
            label={t("talk.seeListing", { what })}
            onPress={() => open({ kind: "listing", id: listing_id, view: "summary" })}
          >
            <Lines
              small={`${role} · ${what}`}
              big={priceOf(listing)}
              photo={<Photo of={{ photo: view.photos ? null : (listing.photos?.[0] ?? null) }} />}
            />
          </PressCard>
        }
      />
    </Panel>
  );
}

/** 처음에 많이 묻는 것. 누르면 적는 칸에 붙어요. */
function asksOf({ category }: ListingView["listing"]) {
  const asks = ["still", "visit"] as const;
  if (category === "factory" || category === "warehouse") return [...asks, "power"] as const;
  return category === "land" ? ([...asks, "build"] as const) : asks;
}

function NotStarted({ of: error }: { readonly of: unknown }) {
  const t = useTranslations("talks.new");
  const { code } = refusalOf(error);
  const why = wordOf(t, `refused.${code}`);
  if (!why) {
    return (
      <Alert color="red" icon="warning" title={t("failed")}>
        {notDone(error, t("failedWhat"))}
      </Alert>
    );
  }
  return (
    <Stack gap="8">
      <Alert color="red" icon="warning">
        {why}
      </Alert>
      {code === "too_many_conversations" && <Inquiry />}
    </Stack>
  );
}
