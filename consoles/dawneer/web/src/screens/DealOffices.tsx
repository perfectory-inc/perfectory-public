/** @jsxImportSource @perfectory/ui */
import { formatDay } from "@perfectory/korean";
import { Alert, Stack, Table, Text } from "@perfectory/ui";

import type { StaffDealRequest } from "@perfectory/platform/member";
import type { SessionInfo } from "../api/session";
import { ConfirmAction } from "../components/ConfirmAction";
import { asked, dealRefusal, onHold, regionsText, toldOffices } from "../lib/deals";
import { useRegionNames } from "../lib/regions";
import type { Act } from "../lib/send";
import type { RecordWork } from "../lib/useDeal";
import { SendAction } from "./DealSendPage";
import { ListingName } from "./ListingName";
import { Section } from "./Section";

/** Telling the brokers where a buyer looks of what they look for, and of nothing else. */
export function Offices({ deal, acts, record }: { deal: StaffDealRequest; acts: boolean; record: RecordWork }) {
  const { regions = [] } = deal.conditions;
  const nameOf = useRegionNames(regions);
  const where = regionsText(regions, nameOf);
  const total = deal.offices_told;
  const times = deal.steps.filter(({ kind }) => kind === "offices_told");
  const reached = times.filter((step) => toldOffices(step) > 0);
  const nobodyNew = times[0] !== undefined && toldOffices(times[0]) === 0;
  return (
    <Section title="지역 중개사에게 알리기">
      <Text as="p" typography="body-small">
        {total === 0
          ? "아직 알리지 않았습니다. 맞는 매물이 없을 때 그 지역의 사무소에 조건만 보낼 수 있습니다."
          : [
              reached[0] && `${formatDay(reached[0].recorded_at)}${reached.length > 1 ? "까지" : "에"}`,
              `사무소 ${total}곳에 알렸습니다.`,
              nobodyNew && "그 뒤로 새로 알릴 사무소는 없었습니다.",
            ]
              .filter(Boolean)
              .join(" ")}
      </Text>
      {total === 0 && nobodyNew && (
        <Alert color="yellow" icon="warning" title="이 지역에 알릴 중개사가 없습니다">
          {`${regions.length > 0 ? `활동지역이 ${where}인` : "활동하는"} 사무소가 아직 없습니다. 회원에게는 알렸다고 보이지 않습니다.`}
        </Alert>
      )}
      {acts && onHold(deal).length === 0 && (
        <Stack align="start">
          <ConfirmAction
            label={total > 0 ? "한 번 더 알리기" : "중개사에게 알리기"}
            title="지역 중개사에게 이 조건을 알릴까요?"
            now={asked(deal, where)}
            effects={[
              "위의 조건만 갑니다. 이름, 연락처, 회원이 적은 글은 가지 않습니다.",
              regions.length > 0
                ? "활동지역이 겹치는 사무소에 알림이 가고, 사무소의 「매수 의뢰」에 보입니다."
                : "지역을 정하지 않은 의뢰라 모든 사무소에 알림이 가고, 사무소의 「매수 의뢰」에 보입니다.",
              total > 0
                ? "이미 알린 사무소에는 다시 가지 않습니다."
                : "제안은 담당자에게만 옵니다. 골라서 보내야 매수자에게 보입니다.",
            ]}
            seen={deal.version}
            onConfirm={() =>
              record(deal, { kind: "offices_told" }, ({ steps }) => {
                const offices = steps[0] ? toldOffices(steps[0]) : 0;
                return offices > 0 ? `사무소 ${offices}곳에 알렸습니다` : undefined;
              })
            }
            refusal={dealRefusal}
          />
        </Stack>
      )}
    </Section>
  );
}

/** The listings that brokers proposed for a request. Its buyer sees none of them until one is sent. */
export function Proposals({
  deal,
  me,
  send,
}: {
  deal: StaffDealRequest;
  me: SessionInfo;
  send: ((listingId: string) => Act) | undefined;
}) {
  if (deal.proposals.length === 0) return null;
  return (
    <Section
      title={`중개사의 제안 ${deal.proposals.length}건`}
      note="매수자에게는 보낸 것만 보입니다. 사무소는 제안하면서 공동중개에 동의했습니다."
    >
      <Table
        label="중개사의 제안"
        rows={deal.proposals}
        rowKey={({ listing_id }) => listing_id}
        columns={[
          { title: "매물", rowHeader: true, wide: true, cell: ({ card, listing_id }) => <ListingName id={listing_id} card={card} me={me} /> },
          { title: "사무소", cell: ({ office_name }) => office_name ?? <Text color="tertiary">이름 모름</Text> },
          { title: "제안한 날", nowrap: true, cell: ({ proposed_at }) => formatDay(proposed_at) },
          {
            title: "할 일",
            untitled: true,
            align: "end",
            nowrap: true,
            drops: true,
            cell: ({ card, listing_id, sent }) =>
              sent ? (
                <Text typography="caption" color="tertiary">
                  보냄
                </Text>
              ) : (
                card && send && <SendAction row={{ listing_id, card }} deal={deal} send={send} />
              ),
          },
        ]}
      />
    </Section>
  );
}
