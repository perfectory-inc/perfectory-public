/** @jsxImportSource @perfectory/ui */
"use client";

import { formatClock, koreaToday } from "@perfectory/korean";
import type { Conversation } from "@perfectory/platform/member";
import { Alert, Button, DatePicker, Form, Select, Stack, TextField } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { useVisiting } from "@/lib/data/visits";
import talksTalkWords from "@/lib/i18n/messages/talks-talk.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { isMine, listingQuery } from "./about";
import { useVisitRefusal } from "./who";

const useTranslations = translationsFrom(talksTalkWords);

/** 회원 서비스가 받는 가장 긴 만날 곳과, 가장 먼 날. */
const PLACE_MAX = 200;
const DAY_MS = 24 * 60 * 60_000;
const FARTHEST_MS = 365 * DAY_MS;
/** 하루의 30분마다, 「00:00」부터 「23:30」까지. */
const TIMES = Array.from(
  { length: 48 },
  (_, at) => `${String(at >> 1).padStart(2, "0")}:${at % 2 ? "30" : "00"}`,
);
const FIRST_TIME = "10:00";
/** 서울에는 여름 시간이 없어요. */
const timeOf = (day: string, time: string) => new Date(`${day}T${time}:00+09:00`);

/** 잡거나 바꾸려는 약속의 처음 값. `keeps` 는 상대가 좋다고 할 때까지 앞의 약속이 그대로인지예요. */
export type Draft = { readonly at?: string; readonly place?: string; readonly keeps?: boolean };

/** 만날 곳에 먼저 적어 두는 매물의 주소. 모두에게 보이는 주소만 적고, 숨긴 매물의 것은 적지 않아요. */
function useOpenAddress(talk: Conversation): string {
  const { listing } = talk;
  const { data: view } = useQuery({
    ...listingQuery(listing?.listing_id ?? ""),
    enabled: listing?.published === true,
  });
  // 올린 쪽은 숨긴 매물도 읽을 수 있어서, 누구에게 보이는지도 봐요.
  if (!view || (isMine(talk) && view.listing.visibility !== "public")) return "";
  return view.address ?? "";
}

/** 고른 날이 안 되는 까닭. */
function dayLack(day: string | undefined, today: string, last: string) {
  if (!day) return "dayLack";
  if (day < today) return "dayPast";
  return day >= last ? "dayFar" : undefined;
}

/** 만날 때와 곳을 골라 상대에게 보내요. 처음에는 내일이 골라져 있어요. */
export function Meet({
  talk,
  from,
  onDone,
}: {
  readonly talk: Conversation;
  readonly from: Draft;
  readonly onDone: () => void;
}) {
  const t = useTranslations("talks.visit");
  const visiting = useVisiting(talk.conversation_id);
  const refusedOf = useVisitRefusal();
  const address = useOpenAddress(talk);
  const [day, setDay] = useState<string | undefined>(() =>
    koreaToday(from.at ? new Date(from.at) : new Date(Date.now() + DAY_MS)),
  );
  const [picked, setPicked] = useState<string | undefined>(from.at ? clockOf(from.at) : FIRST_TIME);
  const [written, setWritten] = useState(from.place);
  // 답을 못 받아 다시 보내도 약속은 하나예요.
  const key = useRef({ of: "", key: "" });
  const now = new Date();
  const [today, last] = [koreaToday(now), koreaToday(new Date(now.getTime() + FARTHEST_MS))];
  // 오늘의 지난 시각은 고를 수 없어요.
  const times = day === today ? TIMES.filter((time) => timeOf(day, time) > now) : TIMES;
  const time = picked && times.includes(picked) ? picked : undefined;
  const place = written ?? address;
  const lack = dayLack(day, today, last);
  const dayCheck = lack && t(`ask.${lack}`);
  const send = () => {
    if (!day || !time || dayCheck) return;
    const visit = {
      starts_at: timeOf(day, time).toISOString(),
      place: place.trim() || t("ask.placeLater"),
    };
    const of = JSON.stringify(visit);
    if (key.current.of !== of) key.current = { of, key: crypto.randomUUID() };
    visiting.mutate({ to: "propose", key: key.current.key, ...visit }, { onSuccess: onDone });
  };
  return (
    <Form onSubmit={send}>
      <Stack gap="16">
        <Stack gap="8">
          <DatePicker
            weekday
            size="m"
            label={t("ask.day")}
            value={day}
            onChange={setDay}
            min={today}
            {...(dayCheck && { check: dayCheck })}
          />
          <Select
            size="m"
            label={t("ask.time")}
            none={t("ask.timeNone")}
            value={time}
            onChange={setPicked}
            options={times.map((value) => ({ value, label: formatClock(timeOf(today, value)) }))}
            {...(!time && { check: t("ask.timeLack") })}
          />
        </Stack>
        <TextField
          label={t("ask.place")}
          value={place}
          onChange={setWritten}
          maxLength={PLACE_MAX}
          {...(!address && !from.place && { help: t("ask.placeHelp") })}
        />
        {visiting.error && (
          <Alert color="red" icon="warning">
            {refusedOf(visiting.error)}
          </Alert>
        )}
        <Button block size="l" type="submit" loading={visiting.isPending}>
          {t("ask.do")}
        </Button>
      </Stack>
    </Form>
  );
}

const CLOCK = new Intl.DateTimeFormat("en-GB", {
  timeZone: "Asia/Seoul",
  hour: "2-digit",
  minute: "2-digit",
});
/** 「10:00」 */
const clockOf = (at: string) => CLOCK.format(new Date(at));
