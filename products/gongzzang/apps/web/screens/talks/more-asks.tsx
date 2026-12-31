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
  Stack,
  Text,
  toast,
} from "@perfectory/ui";
import { usePages, useRead } from "@perfectory/ui/read";
import { TALK_LIMITS } from "@perfectory/ui/talk";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { notDone } from "@/lib/api/not-done";
import { useSavedReplies } from "@/lib/data/saved-replies";
import { type MyListing, type MyListingsScope, myListingsQuery } from "@/lib/listings/mutations";
import { useDealPrice } from "@/lib/listings/price";
import { phoneText } from "@/lib/members/phone-text";
import { ReadList, ReadPart } from "../frame/read-panel";
import { useOffice } from "../me/use-business";
import { Lines, Photo } from "./about";
import { useShortName } from "./who";

/** 대화의 답이 싣는 모양으로: 보내는 동안에도 같은 카드가 보여요. */
const offeredOf = ({ listing, address }: MyListing): ConversationListing => ({
  listing_id: listing.listing_id,
  address,
  category: listing.category ?? null,
  photo: listing.photos?.[0] ?? null,
  published: true,
});

interface Offering {
  /** 이 대화가 이야기하는 매물. */
  readonly but: string | undefined;
  readonly onPick: (listing: ConversationListing) => void;
}

/** 공개된 내 매물 가운데 하나를 골라 보내요. 사무소 사람은 사무소의 매물이에요. */
export const Offers = (offering: Offering): React.ReactElement => (
  <ReadPart read={useOffice()}>
    {(office) => <OffersOf scope={office ? "office" : "own"} {...offering} />}
  </ReadPart>
);

function OffersOf({ scope, but, onPick }: Offering & { readonly scope: MyListingsScope }) {
  const t = useTranslations("talks.offer");
  const priceOf = useDealPrice();
  const nameOf = useShortName();
  const card = (view: MyListing) => {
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
  };
  return (
    <ReadList
      read={usePages(myListingsQuery(scope))}
      none={<Result title={t("none")} description={t("noneWhat")} />}
    >
      {(mine) =>
        mine
          .filter(
            ({ listing, state }) =>
              state.publication === "published" &&
              listing.visibility === "public" &&
              listing.listing_id !== but,
          )
          .map(card)
      }
    </ReadList>
  );
}

/** 본인인증한 내 번호를 보여 주고, 보낼지 한 번 물어요. */
export function MyPhone({
  onSend,
}: {
  readonly onSend: (phone: string) => void;
}): React.ReactElement {
  const t = useTranslations("talks.phone");
  return (
    <ReadPart read={useRead(meOptions())}>
      {({ contact }) => {
        const phone = phoneText(contact?.phone);
        return phone ? (
          <Stack gap="16">
            <Text typography="title">{phone}</Text>
            <Button block size="l" onPress={() => onSend(phone)}>
              {t("send")}
            </Button>
          </Stack>
        ) : (
          <Result title={t("none")} description={t("noneWhat")} />
        );
      }}
    </ReadPart>
  );
}

interface Picking {
  readonly onPick: (text: string) => void;
  /** 하나를 고치거나(`at`) 새로 적어요. */
  readonly onWrite: (at?: number) => void;
}

/** 적어 둔 말들과, 그것을 통째로 다시 적는 일. */
interface Saved {
  readonly texts: readonly string[];
  readonly save: ReturnType<typeof useSavedReplies>["save"];
}

/** 적어 둔 말들. 누르면 적는 칸에 들어가요. */
export function Replies(picking: Picking): React.ReactElement {
  const { texts, save } = useSavedReplies();
  return <ReadPart read={texts}>{(had) => <Had texts={had} save={save} {...picking} />}</ReadPart>;
}

function Had({ texts, save, onPick, onWrite }: Saved & Picking) {
  const t = useTranslations("talks.replies");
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
          {notDone(save.error, t("failed"))}
        </Alert>
      )}
      {texts.length < TALK_LIMITS.replies ? (
        <Button block size="l" color="neutral" variant="weak" onPress={() => onWrite()}>
          {t("add")}
        </Button>
      ) : (
        <Text as="p" typography="caption" color="tertiary">
          {t("full", { count: TALK_LIMITS.replies })}
        </Text>
      )}
    </Stack>
  );
}

interface Writing {
  /** 고치는 말의 자리. 없으면 새로 적어요. */
  readonly at: number | undefined;
  readonly onDone: () => void;
}

/** 자주 쓰는 말 하나를 적어요. 통째로 다시 적으니, 적어 둔 것을 읽기 전에는 적지 않아요. */
export function Reply(writing: Writing): React.ReactElement {
  const { texts, save } = useSavedReplies();
  return <ReadPart read={texts}>{(had) => <One texts={had} save={save} {...writing} />}</ReadPart>;
}

function One({ texts, save, at, onDone }: Saved & Writing) {
  const t = useTranslations("talks.replies");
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
          maxLength={TALK_LIMITS.reply}
        />
        {save.isError && (
          <Alert color="red" icon="warning">
            {notDone(save.error, t("failed"))}
          </Alert>
        )}
        <Button block size="l" type="submit" loading={save.isPending}>
          {t("save")}
        </Button>
      </Stack>
    </Form>
  );
}
