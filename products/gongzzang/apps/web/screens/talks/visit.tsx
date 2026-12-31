/** @jsxImportSource @perfectory/ui */
"use client";

import type {
  ComingVisit,
  Conversation,
  ConversationMessage,
  ConversationMessages,
  VisitState,
} from "@perfectory/platform/member";
import {
  Badge,
  Button,
  Icon,
  IconButton,
  Menu,
  type MenuProps,
  type PanelQuestion,
  Skeleton,
  Stack,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import dynamic from "next/dynamic";
import { useState } from "react";
import type { Line } from "@/lib/data/talks";
import { useVisiting } from "@/lib/data/visits";
import talksTalkWords from "@/lib/i18n/messages/talks-talk.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import type { Draft } from "./meet";
import { useAhead, useVisitRefusal, useVisitWhen } from "./who";

const useTranslations = translationsFrom(talksTalkWords);

// 약속을 잡지 않는 동안에는 달력이 없어도 돼요.
const Meet = dynamic(() => import("./meet").then((loaded) => loaded.Meet), {
  loading: () => <Skeleton size="block" />,
});

type Asked = Draft | { readonly cancel: number };

/** 대화의 방문 약속: 보내는 칸의 할 일, 글마다의 카드와 말, 대화 맨 위의 정해진 약속, 묻는 창. */
export function useVisits(
  talk: Conversation,
  lines: readonly Line[],
  visits: ConversationMessages["visits"] = [],
  /** 답할 수 있는 대화인가. */
  open: boolean,
) {
  const t = useTranslations("talks.visit");
  const whenOf = useVisitWhen();
  const refusedOf = useVisitRefusal();
  const [asked, setAsked] = useState<Asked>();
  const visiting = useVisiting(talk.conversation_id);
  const onClose = () => setAsked(undefined);
  const now = Date.now();
  const coming = useAhead(talk.visit);

  const answer = (to: "agree" | "cancel", number: number, done?: string) =>
    visiting.mutate(
      { to, number },
      {
        onSuccess: () => done && toast(done),
        onError: (error) => toast(refusedOf(error), { done: false }),
        onSettled: onClose,
      },
    );

  const cardOf = (said: ConversationMessage) => {
    if (said.visit?.step !== "proposed" || said.unsent) return undefined;
    const { number, starts_at } = said.visit;
    const place = said.text ?? "";
    const state = visits.find((visit) => visit.number === number)?.state ?? "proposed";
    const waits = state === "proposed" && Date.parse(starts_at) > now;
    return (
      <Stack gap="12">
        <Stack gap="4">
          <Stack row between align="center" gap="8">
            <Text typography="caption" color="tertiary">
              {t("title")}
            </Text>
            {!waits && <StateBadge state={state} />}
          </Stack>
          <Text typography="body" strong>
            {whenOf(starts_at, now)}
          </Text>
          <Text typography="body-small" color="secondary">
            {place}
          </Text>
        </Stack>
        {waits && said.mine && (
          <Stack row between align="center" gap="8">
            <Text typography="caption" color="tertiary">
              {t("waiting")}
            </Text>
            {open && (
              <TextButton
                size="caption"
                color="neutral"
                onPress={() => visiting.isPending || answer("cancel", number, t("cancelled"))}
              >
                {t("cancel")}
              </TextButton>
            )}
          </Stack>
        )}
        {waits && !said.mine && open && (
          <Stack row gap="8">
            <Button
              size="s"
              loading={visiting.isPending}
              onPress={() => answer("agree", number, t("agreed"))}
            >
              {t("agree")}
            </Button>
            <Button
              size="s"
              color="neutral"
              variant="weak"
              onPress={() => setAsked({ at: starts_at, place })}
            >
              {t("another")}
            </Button>
            <Button
              size="s"
              color="neutral"
              variant="weak"
              onPress={() => visiting.isPending || answer("cancel", number)}
            >
              {t("refuse")}
            </Button>
          </Stack>
        )}
      </Stack>
    );
  };

  /** 약속에 답한 글에는 적은 말이 없어서, 무엇을 했는지로 말해요. */
  const textOf = (said: ConversationMessage): string | undefined => {
    if (!said.visit) return undefined;
    const { step, number, starts_at } = said.visit;
    if (step === "proposed") return "";
    const when = whenOf(starts_at, now);
    if (step === "agreed") return t("said.agreed", { when });
    const of = lines.filter((line) => line.said?.visit?.number === number);
    const refused =
      of.some((line) => line.said?.number === number && line.said.mine !== said.mine) &&
      !of.some((line) => line.said?.visit?.step === "agreed");
    return t(refused ? "said.refused" : "said.cancelled", { when });
  };

  const ask = (): PanelQuestion | undefined => {
    if (!asked) return undefined;
    if ("cancel" in asked) {
      return {
        title: t("stop.title"),
        description: t("stop.what"),
        onClose,
        children: (
          <Button
            block
            size="l"
            color="danger"
            loading={visiting.isPending}
            onPress={() => answer("cancel", asked.cancel, t("cancelled"))}
          >
            {t("stop.do")}
          </Button>
        ),
      };
    }
    return {
      title: t("ask.title"),
      description: t(asked.keeps ? "ask.keeps" : "ask.what"),
      onClose,
      children: <Meet talk={talk} from={asked} onDone={onClose} />,
    };
  };

  const more: NonNullable<MenuProps["items"]> = open
    ? [
        {
          label: t("title"),
          icon: "calendar",
          onPress: () => setAsked(coming ? { keeps: true } : {}),
        },
      ]
    : [];

  return {
    cardOf,
    textOf,
    more,
    ask: open ? ask() : undefined,
    coming: coming && (
      <Coming
        visit={coming}
        now={now}
        {...(open && {
          onChange: ({ starts_at, place, number }: ComingVisit) => ({
            change: () => setAsked({ at: starts_at, place: place ?? "", keeps: true }),
            cancel: () => setAsked({ cancel: number }),
          }),
        })}
      />
    ),
  };
}

function StateBadge({ state }: { readonly state: VisitState }) {
  const t = useTranslations("talks.visit.state");
  // 답 없이 때가 지난 제안이에요.
  if (state === "proposed") return <Badge>{t("late")}</Badge>;
  return <Badge color={state === "agreed" ? "blue" : "grey"}>{t(state)}</Badge>;
}

/** 정해진 약속: 대화 맨 위에 늘 보여요. */
function Coming({
  visit,
  now,
  onChange,
}: {
  readonly visit: ComingVisit;
  readonly now: number;
  readonly onChange?: (visit: ComingVisit) => {
    readonly change: () => void;
    readonly cancel: () => void;
  };
}) {
  const t = useTranslations("talks.visit");
  const whenOf = useVisitWhen();
  const acts = onChange?.(visit);
  return (
    <Stack row between align="center" gap="8">
      <Stack row align="center" gap="8">
        <Icon name="calendar" />
        <Stack>
          <Text typography="body-small" strong>
            {whenOf(visit.starts_at, now)}
          </Text>
          {visit.place && (
            <Text typography="caption" color="tertiary">
              {visit.place}
            </Text>
          )}
        </Stack>
      </Stack>
      {acts && (
        <Menu
          label={t("menu")}
          trigger={<IconButton opens icon="more" label={t("menu")} />}
          items={[
            { label: t("change"), icon: "calendar", onPress: acts.change },
            { label: t("stop.do"), icon: "close", danger: true, onPress: acts.cancel },
          ]}
        />
      )}
    </Stack>
  );
}
