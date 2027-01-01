/** @jsxImportSource @perfectory/ui */
import { formatDay } from "@perfectory/korean";
import { Card, Text, TextButton, toast } from "@perfectory/ui";
import { useQueryClient } from "@tanstack/react-query";

import type { ListingUnderContract } from "@perfectory/platform/member";
import type { SessionInfo } from "../api/session";
import { ConfirmAction } from "../components/ConfirmAction";
import { cardTitle, daysLeft, dealRefusal, LISTING_REASON, NOT_SHOWN, runs, SIDE } from "../lib/deals";
import { useStaffNames } from "../lib/staffNames";
import { ListingName } from "./ListingName";
import { DealTabs } from "./TalkPages";
import { noRight } from "../lib/refusal";
import { releaseListing } from "@perfectory/platform/listing";
import { staffListingsUnderContractInfiniteOptions } from "@perfectory/platform/member/query";
import { usePages } from "@perfectory/ui/read";
import { paged, readAgain, rowsOf } from "../lib/asks";
import { act } from "../lib/send";
import { Screen } from "../parts/Screen";
import { Listed } from "../parts/Shown";

/** The listings the brokerage holds under a contract, and giving one back before its end. */
export function HeldPage({ me }: { me: SessionInfo }) {
  const queries = useQueryClient();
  const read = usePages(paged(staffListingsUnderContractInfiniteOptions()));
  const rows = rowsOf(read);
  const staffName = useStaffNames(rows?.map((row) => row.assigned_to) ?? []);

  const release = ({ listing_id, listing_version }: ListingUnderContract) =>
    act(
      releaseListing,
      { path: { listing_id }, headers: { "If-Match": `"${listing_version}"` } },
      {
        done: () => toast("매물을 돌려줬습니다"),
        reread: () => readAgain(queries, "staffListingsUnderContract", "staffDealRequest", "staffDealRequests"),
      },
    );

  return (
    <Screen
      title="맡은 매물"
      note="중개 계약을 적은 매물입니다. 끝나는 날이 가까운 것부터 보입니다."
      beside={<DealTabs current="held" />}
    >
      <Card gap="16">
        <Listed
          read={read}
          rows={rows}
          lost={{ title: "맡은 매물을 불러오지 못했습니다", why: (error) => dealRefusal(error, { 403: noRight("맡은 매물을 볼"), 404: "없는 매물입니다." }) }}
          none="지금 맡은 매물이 없습니다"
          label="맡은 매물"
          rowKey={(row) => row.listing_id}
          columns={[
            {
              title: "매물",
              rowHeader: true,
              wide: true,
              cell: ({ card, listing_id }) => <ListingName id={listing_id} card={card} me={me} />,
            },
            {
              title: "의뢰",
              nowrap: true,
              cell: ({ number, request_id }) =>
                request_id && number !== null ? (
                  <TextButton href={`/deals/${request_id}`}>{`${SIDE.sell} ${number}`}</TextButton>
                ) : (
                  <Text color="tertiary">지워진 의뢰</Text>
                ),
            },
            { title: "계약 기간", nowrap: true, cell: runs },
            { title: "남은 날", align: "end", nowrap: true, cell: (row) => daysLeft(row.ends_on) },
            {
              title: "맡은 사람",
              nowrap: true,
              cell: (row) => (row.assigned_to ? staffName(row.assigned_to) : <Text color="tertiary">없음</Text>),
            },
            {
              title: "할 일",
              untitled: true,
              align: "end",
              nowrap: true,
              drops: true,
              cell: (row) =>
                me.can.includes("releaseListing") && (
                  <ConfirmAction
                    size="s"
                    label="돌려주기"
                    title="매물을 매도자에게 돌려줄까요?"
                    now={[
                      ["매물", row.card ? cardTitle(row.card) : NOT_SHOWN],
                      ["계약 끝나는 날", formatDay(row.ends_on)],
                    ]}
                    effects={[
                      "매물이 직거래로 돌아가고, 매도자가 직접 고칠 수 있습니다.",
                      "맡은 동안 필지나 건물이 바뀌었으면 등기부 검토를 다시 받습니다.",
                      "플랫폼중개법인이 처음부터 올린 매물이면 돌려주는 대신 내립니다.",
                    ]}
                    seen={row.listing_version}
                    onConfirm={() => release(row)}
                    refusal={(error) => dealRefusal(error, LISTING_REASON)}
                  />
                ),
            },
          ]}
        />
      </Card>
    </Screen>
  );
}
