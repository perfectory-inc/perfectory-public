/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConversationListing } from "@perfectory/platform/member";
import { meOptions } from "@perfectory/platform/member/query";
import {
  Alert,
  Button,
  Form,
  IconButton,
  Menu,
  MultilineTextField,
  PressCard,
  Result,
  Skeleton,
  Stack,
  Text,
  toast,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { REPLIES_MAX, REPLY_MAX, useSavedReplies } from "@/lib/data/saved-replies";
import frameWords from "@/lib/i18n/messages/frame.ko.json";
import talksTalkWords from "@/lib/i18n/messages/talks-talk.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import type { MyListing } from "@/lib/listings/mutations";
import { useDealPrice } from "@/lib/listings/price";
import { phoneText } from "@/lib/members/phone-text";
import { Seen } from "@/parts/card";
import { useOffice } from "../me/use-business";
import { useMyListings } from "../sell/use-my-listings";
import { Lines, Photo } from "./about";
import { useShortName } from "./who";

const useTranslations = translationsFrom(frameWords, talksTalkWords);

/** 읽는 동안과 읽지 못했을 때. 읽었으면 null. */
function Waits({
  read,
}: {
  readonly read: {
    readonly isPending: boolean;
    readonly isError: boolean;
    readonly refetch: () => unknown;
  };
}) {
  const t = useTranslations("frame.waiting");
  if (read.isPending) return <Skeleton size="block" />;
  if (!read.isError) return null;
  return (
    <Result
      failed
      title={t("failed")}
      action={
        <Button size="s" color="neutral" variant="weak" onPress={() => void read.refetch()}>
          {t("reload")}
        </Button>
      }
    />
  );
}

/** 대화의 답이 싣는 모양으로: 보내는 동안에도 같은 카드가 보여요. */
const offeredOf = ({ listing, address }: MyListing): ConversationListing => ({
  listing_id: listing.listing_id,
  address,
  category: listing.category ?? null,
  photo: listing.photos?.[0] ?? null,
  published: true,
});

/** 공개된 내 매물 가운데 하나를 골라 보내요. */
export function Offers({
  but,
  onPick,
}: {
  /** 이 대화가 이야기하는 매물. */
  readonly but: string | undefined;
  readonly onPick: (listing: ConversationListing) => void;
}): React.ReactElement {
  const t = useTranslations("talks.offer");
  const priceOf = useDealPrice();
  const nameOf = useShortName();
  const read = useMyListings(useOffice() ? "office" : "own");
  const mine = (read.data?.pages.flatMap(({ items }) => items) ?? []).filter(
    ({ listing, state }) =>
      state.publication === "published" &&
      listing.visibility === "public" &&
      listing.listing_id !== but,
  );
  if (!read.data) return <Waits read={read} />;
  return (
    <Stack gap="8">
      {mine.map((view) => {
        const { listing } = view;
        const offered = offeredOf(view);
        const what = nameOf(offered);
        return (
          <PressCard
            key={listing.listing_id}
            lined
            label={t("send", { what })}
            onPress={() => onPick(offered)}
          >
            <Lines small={what} big={priceOf(listing)} photo={<Photo of={offered} />} />
          </PressCard>
        );
      })}
      {read.hasNextPage && (
        <Seen key={read.data.pages.length} onSeen={() => void read.fetchNextPage()}>
          <Skeleton size="block" />
        </Seen>
      )}
      {mine.length === 0 && !read.hasNextPage && (
        <Result title={t("none")} description={t("noneWhat")} />
      )}
    </Stack>
  );
}

/** 본인인증한 내 번호를 보여 주고, 보낼지 한 번 물어요. */
export function MyPhone({
  onSend,
}: {
  readonly onSend: (phone: string) => void;
}): React.ReactElement {
  const t = useTranslations("talks.phone");
  const read = useQuery(meOptions());
  if (!read.data) return <Waits read={read} />;
  const phone = phoneText(read.data.contact?.phone);
  if (!phone) return <Result title={t("none")} description={t("noneWhat")} />;
  return (
    <Stack gap="16">
      <Text typography="title">{phone}</Text>
      <Button block size="l" onPress={() => onSend(phone)}>
        {t("send")}
      </Button>
    </Stack>
  );
}

/** 적어 둔 말들. 누르면 적는 칸에 들어가요. */
export function Replies({
  onPick,
  onWrite,
}: {
  readonly onPick: (text: string) => void;
  /** 하나를 고치거나(`at`) 새로 적어요. */
  readonly onWrite: (at?: number) => void;
}): React.ReactElement {
  const t = useTranslations("talks.replies");
  const { read, texts, save } = useSavedReplies();
  if (!read.data) return <Waits read={read} />;
  const remove = (at: number) =>
    save.mutate(texts.toSpliced(at, 1), {
      onSuccess: () => toast(t("removed")),
    });
  return (
    <Stack gap="16">
      {texts.length === 0 && (
        <Text as="p" typography="body-small" color="secondary">
          {t("none")}
        </Text>
      )}
      <Stack gap="8">
        {texts.map((text, at) => (
          <Stack key={text} row align="center" gap="4">
            <Stack grow>
              <PressCard lined label={text} onPress={() => onPick(text)}>
                <Text typography="body-small">{text}</Text>
              </PressCard>
            </Stack>
            <Menu
              label={t("menu")}
              trigger={<IconButton opens icon="more" size="s" label={t("menu")} />}
              items={[
                { label: t("edit"), icon: "document", onPress: () => onWrite(at) },
                {
                  label: t("remove"),
                  icon: "trash",
                  danger: true,
                  onPress: () => save.isPending || remove(at),
                },
              ]}
            />
          </Stack>
        ))}
      </Stack>
      {save.isError && (
        <Alert color="red" icon="warning">
          {t("failed")}
        </Alert>
      )}
      {texts.length < REPLIES_MAX ? (
        <Button block size="l" color="neutral" variant="weak" onPress={() => onWrite()}>
          {t("add")}
        </Button>
      ) : (
        <Text as="p" typography="caption" color="tertiary">
          {t("full", { count: REPLIES_MAX })}
        </Text>
      )}
    </Stack>
  );
}

/** 자주 쓰는 말 하나를 적어요. */
export function Reply({
  at,
  onDone,
}: {
  /** 고치는 말의 자리. 없으면 새로 적어요. */
  readonly at: number | undefined;
  readonly onDone: () => void;
}): React.ReactElement {
  const t = useTranslations("talks.replies");
  const { texts, save } = useSavedReplies();
  const [text, setText] = useState(at === undefined ? "" : (texts[at] ?? ""));
  const send = () => {
    const said = text.trim();
    save.mutate(at === undefined ? [...texts, said] : texts.with(at, said), {
      onSuccess: onDone,
    });
  };
  return (
    <Form onSubmit={send}>
      <Stack gap="16">
        <MultilineTextField
          required
          label={t("title")}
          value={text}
          onChange={setText}
          maxLength={REPLY_MAX}
        />
        {save.isError && (
          <Alert color="red" icon="warning">
            {t("failed")}
          </Alert>
        )}
        <Button block size="l" type="submit" loading={save.isPending}>
          {t("save")}
        </Button>
      </Stack>
    </Form>
  );
}
