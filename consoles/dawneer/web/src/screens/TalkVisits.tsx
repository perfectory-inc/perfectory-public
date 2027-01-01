/** @jsxImportSource @perfectory/ui */
import { formatClock, formatTime, koreaToday } from "@perfectory/korean";
import { Badge, Button, type ChatBubble, DatePicker, type MenuProps, Select, Stack, Text, TextField, toast } from "@perfectory/ui";
import { TALK_LIMITS } from "@perfectory/ui/talk";
import { type ReactNode, useState } from "react";

import { type ConversationMessage, type ConversationVisit, staffAgreeVisit, staffCancelVisit, staffProposeVisit } from "@perfectory/platform/member";
import { ActDialog } from "../components/ConfirmAction";
import { talkRefusal } from "../lib/talk";
import { once } from "../lib/asks";

/** How far off a visit may be. */
const FARTHEST_MS = TALK_LIMITS.visitYears * 365 * 86_400_000;
/** Every half hour of a day, `00:00` to `23:30`. */
const TIMES = Array.from({ length: 48 }, (_, at) => `${String(at >> 1).padStart(2, "0")}:${at % 2 ? "30" : "00"}`);
/** Seoul keeps no summer time. */
const timeOf = (day: string, time: string) => new Date(`${day}T${time}:00+09:00`);

/** How a visit stands; a proposal nobody answered in time is still `proposed`. */
const STATE = { agreed: "약속됨", cancelled: "취소됨", changed: "다른 약속으로 바뀜", proposed: "시간이 지남" } as const;

type Asked = { act: "propose" } | { act: "refuse" | "cancel"; visit: ConversationVisit };

/** The visits of a conversation: what each proposal shows and lets staff answer, the one ahead, and the dialog that asks. */
export function useVisits(
  id: string,
  visits: ConversationVisit[],
  messages: ConversationMessage[],
  /** Whether something may be done here: by who answers, in an open conversation. */
  acts: boolean,
  reread: () => Promise<unknown>,
): { cardOf: (message: ConversationMessage) => ChatBubble["card"]; ahead: ReactNode; more: NonNullable<MenuProps["items"]>; dialogs: ReactNode } {
  const [asked, setAsked] = useState<Asked>();
  const [agreeing, setAgreeing] = useState(false);
  const [day, setDay] = useState<string>();
  const [picked, setPicked] = useState<string | undefined>("10:00");
  const [place, setPlace] = useState("");
  const now = Date.now();
  const coming = ({ starts_at }: ConversationVisit) => Date.parse(starts_at) > now;
  const placeOf = (number: number) => messages.find((message) => message.number === number)?.text;

  const agree = async (number: number) => {
    setAgreeing(true);
    try {
      await staffAgreeVisit({ path: { conversation_id: id, number } });
      toast("방문 약속을 정했습니다");
    } catch (error) {
      toast(talkRefusal(error as Error), { done: false });
    }
    await reread();
    setAgreeing(false);
  };

  const cardOf = ({ visit: said, text, mine, unsent }: ConversationMessage): ReactNode => {
    if (said?.step !== "proposed" || unsent) return undefined;
    const visit = visits.find(({ number }) => number === said.number) ?? { number: said.number, starts_at: said.starts_at, state: "proposed" };
    const waits = visit.state === "proposed" && coming(visit);
    return (
      <Stack gap="12">
        <Stack gap="4">
          <Stack row wrap align="center" gap="8">
            <Text typography="caption" color="tertiary">
              방문 약속 제안
            </Text>
            {!waits && <Badge color={visit.state === "agreed" ? "blue" : "grey"}>{STATE[visit.state]}</Badge>}
          </Stack>
          <Text strong>{formatTime(visit.starts_at)}</Text>
          <Text typography="body-small" color="secondary">
            {text}
          </Text>
        </Stack>
        {waits && mine && (
          <Text typography="caption" color="tertiary">
            상대의 답을 기다리고 있습니다.
          </Text>
        )}
        {waits && acts && (
          <Stack row wrap gap="8">
            {!mine && (
              <Button size="s" loading={agreeing} onPress={() => void agree(visit.number)}>
                수락
              </Button>
            )}
            <Button size="s" color="neutral" variant="weak" onPress={() => setAsked({ act: mine ? "cancel" : "refuse", visit })}>
              {mine ? "제안 취소" : "거절"}
            </Button>
          </Stack>
        )}
      </Stack>
    );
  };

  const agreed = visits.find((visit) => visit.state === "agreed" && coming(visit));
  const today = koreaToday();
  const last = koreaToday(new Date(now + FARTHEST_MS));
  // What has passed today cannot be picked.
  const times = day === today ? TIMES.filter((time) => timeOf(day, time).getTime() > now) : TIMES;
  const time = picked && times.includes(picked) ? picked : undefined;
  const lack = !day ? "만날 날을 골라 주세요." : day < today ? "오늘이나 그 뒤로 골라 주세요." : day >= last ? `${TALK_LIMITS.visitYears}년 안의 날을 골라 주세요.` : undefined;
  const answered = asked && "visit" in asked ? asked : undefined;
  const onClose = () => setAsked(undefined);

  return {
    cardOf,
    ahead: agreed && (
      <Stack row between wrap align="center" gap="8">
        <Stack>
          <Text typography="body-small" strong>
            {`방문 약속: ${formatTime(agreed.starts_at)}`}
          </Text>
          {placeOf(agreed.number) && (
            <Text typography="caption" color="tertiary">
              {placeOf(agreed.number)}
            </Text>
          )}
        </Stack>
        {acts && (
          <Button size="s" color="neutral" variant="weak" onPress={() => setAsked({ act: "cancel", visit: agreed })}>
            약속 취소
          </Button>
        )}
      </Stack>
    ),
    more: [{ label: "방문 약속 제안", icon: "calendar", onPress: () => setAsked({ act: "propose" }) }],
    dialogs: acts && (
      <>
        <ActDialog
          open={asked?.act === "propose"}
          onClose={onClose}
          title="방문 약속을 제안할까요?"
          confirm="제안하기"
          effects={[
            "상대가 수락하면 약속이 정해집니다. 하루 전과 한 시간 전에 상대에게 알림이 가고, 직원에게는 가지 않습니다.",
            agreed && "지금 정해진 약속은 상대가 새 제안을 수락할 때까지 그대로입니다.",
          ].filter(Boolean)}
          onConfirm={async () => {
            if (!day || !time) return;
            const ask = { path: { conversation_id: id }, body: { starts_at: timeOf(day, time).toISOString(), place: place.trim() } };
            await once(["visit", ask], (key) => staffProposeVisit({ ...ask, headers: { "Idempotency-Key": key } }));
            setDay(undefined);
            setPlace("");
            await reread();
          }}
          refusal={talkRefusal}
        >
          <DatePicker weekday label="날짜" size="m" value={day} min={today} check={lack} onChange={setDay} />
          <Select
            label="시간"
            none="고르세요"
            size="m"
            value={time}
            options={times.map((value) => ({ value, label: formatClock(timeOf(today, value)) }))}
            check={time ? undefined : "만날 시간을 골라 주세요."}
            onChange={setPicked}
          />
          <TextField
            label="만날 곳"
            help="상대에게 그대로 보입니다. 주소를 숨긴 매물이면 자세한 주소를 적지 마세요."
            value={place}
            maxLength={TALK_LIMITS.place}
            check={place.trim() ? undefined : "만날 곳을 적어 주세요."}
            onChange={setPlace}
          />
        </ActDialog>
        <ActDialog
          open={answered !== undefined}
          onClose={onClose}
          title={answered?.act === "refuse" ? "방문 약속 제안을 거절할까요?" : "방문 약속을 취소할까요?"}
          confirm={answered?.act === "refuse" ? "거절" : "약속 취소"}
          danger
          now={answered ? [["만나는 때", formatTime(answered.visit.starts_at)]] : []}
          effects={["상대의 대화에도 그렇게 보입니다. 다시 만나려면 새로 제안해야 합니다."]}
          onConfirm={async () => {
            if (!answered) return;
            await staffCancelVisit({ path: { conversation_id: id, number: answered.visit.number } });
            await reread();
          }}
          refusal={talkRefusal}
        />
      </>
    ),
  };
}
