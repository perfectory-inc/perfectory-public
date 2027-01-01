/** @jsxImportSource @perfectory/ui */
import { formatDay, koreaToday } from "@perfectory/korean";
import { DatePicker, InfoList, RadioCards, Select, Stack, Text, TextField } from "@perfectory/ui";
import { useState } from "react";

import type { DealClosing, StaffDealRequest } from "@perfectory/platform/member";
import type { SessionInfo } from "../api/session";
import { ConfirmAction } from "../components/ConfirmAction";
import { cardTitle, CLOSING, dealRefusal, dealStatus, LISTING_REASON, listingIn, NOT_SHOWN, runs } from "../lib/deals";
import type { EntrustListing, RecordWork } from "../lib/useDeal";
import { Section } from "./Section";

type Acts = { deal: StaffDealRequest; record: RecordWork };

/** What is signed for a request, and how it ends. Only for who acts on it. */
export function DealContract({ deal, record, entrust }: Acts & { entrust: EntrustListing }) {
  if (deal.status === "settling") return <Sale deal={deal} record={record} />;
  const { contract } = deal;
  const may = deal.listing_version !== null && !deal.must_agree_again;
  return (
    <>
      {may && !contract && (
        <Section title="중개 계약" note="매도자를 확인하고 계약서를 쓴 뒤에 적습니다. 그 전에는 매물이 바뀌지 않습니다.">
          <Stack align="start">
            <Entrust deal={deal} entrust={entrust} />
          </Stack>
        </Section>
      )}
      <Section title="계약과 끝내기">
        <Stack row gap="8" wrap>
          {may && contract && <Entrust key={runs(contract)} deal={deal} entrust={entrust} />}
          {deal.side === "buy" && <Brokerage deal={deal} record={record} />}
          <SaleSigned deal={deal} record={record} />
          <Close deal={deal} record={record} />
        </Stack>
      </Section>
    </>
  );
}

const PASSES = {
  main: true,
  label: "계약 적고 옮기기",
  title: "중개 계약을 적고 매물을 옮길까요?",
  said: "중개 계약을 적고 매물을 옮겼습니다",
  effects: [
    "매물의 담당이 플랫폼중개법인으로 바뀝니다. 매물 번호, 사진, 관심 수는 그대로입니다.",
    "맡은 동안 매도자는 보기만 합니다. 고치는 일은 담당자가 공짱에서 합니다.",
  ],
};
const OURS = { main: true, label: "계약 적기", title: "이 매물의 중개 계약을 적을까요?", said: "중개 계약을 적었습니다", effects: [] };
const AGAIN = { label: "계약 기간 고치기", title: "중개 계약의 기간을 고칠까요?", said: "계약 기간을 고쳤습니다", effects: [] };

/** Writes the contract with the seller, which makes their listing the brokerage's until it ends; or its days again. */
function Entrust({ deal, entrust }: { deal: StaffDealRequest; entrust: EntrustListing }) {
  const { contract, listing } = deal;
  const [from, setFrom] = useState<string | undefined>(contract?.starts_on ?? koreaToday);
  const [to, setTo] = useState<string | undefined>(contract?.ends_on);
  const today = koreaToday();
  const ours = listing?.handled_by === "platform_brokerage";
  const { said, effects, ...act } = contract ? AGAIN : ours ? OURS : PASSES;
  return (
    <ConfirmAction
      {...act}
      now={[
        ["매물", listing ? cardTitle(listing) : NOT_SHOWN],
        contract ? ["지금 기간", runs(contract)] : ["지금", ours ? "플랫폼중개법인이 올린 매물" : "매도자가 올린 직거래 매물"],
      ]}
      effects={[
        ...effects,
        deal.conditions.site
          ? "끝나는 날이 지나면 매물이 저절로 내려갑니다."
          : "끝나는 날이 지나면 매물이 저절로 매도자에게 돌아갑니다.",
      ]}
      seen={deal.listing_version ?? undefined}
      onConfirm={async () => {
        if (from && to) await entrust(deal, { from, to }, said);
      }}
      refusal={(error) => dealRefusal(error, LISTING_REASON)}
    >
      <Stack row gap="8" wrap>
        <DatePicker
          label="시작하는 날"
          value={from}
          onChange={setFrom}
          check={!from ? "시작하는 날을 골라 주세요" : from > today ? "오늘보다 뒤일 수 없습니다" : undefined}
        />
        <DatePicker
          label="끝나는 날"
          value={to}
          onChange={setTo}
          check={!to ? "끝나는 날을 골라 주세요" : to < today ? "오늘보다 앞일 수 없습니다" : undefined}
        />
      </Stack>
    </ConfirmAction>
  );
}

/** A sale that waits for its balance. */
function Sale({ deal, record }: Acts) {
  const listingId = deal.steps.find((step) => step.kind === "sale_signed")?.listing_id;
  const card = listingId ? listingIn(deal, listingId) : undefined;
  return (
    <Section title="매매 계약">
      <InfoList
        rows={[
          ["매물", card ? cardTitle(card) : NOT_SHOWN],
          deal.settle_on !== null && ["잔금 치를 날", formatDay(deal.settle_on)],
        ]}
      />
      <Stack row gap="8" wrap>
        <ConfirmAction
          main
          label="거래됨으로 끝내기"
          title="잔금을 치렀습니까?"
          effects={["의뢰가 끝납니다. 끝난 의뢰는 다시 열 수 없습니다.", "회원의 「내 의뢰」에 「끝났어요」로 보입니다."]}
          seen={deal.version}
          onConfirm={() => record(deal, { kind: "ended", reason: "traded" }, "거래됨으로 끝냈습니다")}
          refusal={dealRefusal}
        />
        <ConfirmAction
          label="계약이 깨짐"
          title="매매 계약이 깨졌습니까?"
          effects={[
            `「${dealStatus({ side: deal.side, status: "working" })[0]}」으로 돌아갑니다.`,
            "내린 매물은 공짱에서 다시 올려야 합니다.",
          ]}
          seen={deal.version}
          memo="메모"
          memoHelp="의뢰 담당과 관리자만 봅니다"
          memoOptional
          onConfirm={(memo) => record(deal, { kind: "sale_broken" }, "매매 계약이 깨진 것을 적었습니다", memo)}
          refusal={dealRefusal}
        />
      </Stack>
    </Section>
  );
}

/** The contract with the buyer; the seller's is [`Entrust`]. */
function Brokerage({ deal, record }: Acts) {
  const [from, setFrom] = useState<string | undefined>(koreaToday);
  const [to, setTo] = useState<string>();
  const wrong = !to ? "끝나는 날을 골라 주세요" : from && to < from ? "시작하는 날보다 앞일 수 없습니다" : undefined;
  return (
    <ConfirmAction
      label="중개 계약함"
      title="매수자와 맺은 중개 계약을 적을까요?"
      effects={["이 의뢰의 「한 일」에 계약 기간이 남습니다."]}
      seen={deal.version}
      onConfirm={async () => {
        if (from && to) await record(deal, { kind: "contracted", starts_on: from, ends_on: to }, "중개 계약을 적었습니다");
      }}
      refusal={dealRefusal}
    >
      <Stack row gap="8" wrap>
        <DatePicker label="시작하는 날" value={from} onChange={setFrom} check={from ? undefined : "시작하는 날을 골라 주세요"} />
        <DatePicker label="끝나는 날" value={to} onChange={setTo} check={wrong} />
      </Stack>
    </ConfirmAction>
  );
}

/** What may be sold for a request: what was sent to its buyer, or the listing of its seller once the brokerage holds it. */
function sellable(deal: StaffDealRequest): { value: string; label: string }[] {
  if (deal.side === "sell")
    return deal.listing_id && deal.listing?.handled_by === "platform_brokerage"
      ? [{ value: deal.listing_id, label: cardTitle(deal.listing) }]
      : [];
  return deal.listings
    .filter(({ sent }) => sent)
    .map(({ listing_id, card }) => ({ value: listing_id, label: card ? cardTitle(card) : NOT_SHOWN }));
}

function SaleSigned({ deal, record }: Acts) {
  const listings = sellable(deal);
  const only = listings.length === 1 ? listings[0]?.value : undefined;
  const [picked, setPicked] = useState<string>();
  const [on, setOn] = useState<string | undefined>(koreaToday);
  const [settles, setSettles] = useState<string>();
  if (deal.status !== "working" || listings.length === 0) return null;
  const listingId = only ?? picked;
  return (
    <ConfirmAction
      label="매매 계약함"
      title="매매 계약을 적을까요?"
      {...(only ? { now: [["매물", listings[0]?.label]] } : {})}
      effects={["「계약함」이 됩니다.", "잔금을 치른 뒤에 직접 끝내야 합니다. 저절로 끝나지 않습니다."]}
      seen={deal.version}
      onConfirm={async () => {
        if (listingId && on && settles)
          await record(
            deal,
            { kind: "sale_signed", listing_id: listingId, signed_on: on, settle_on: settles },
            "매매 계약을 적었습니다",
          );
      }}
      refusal={dealRefusal}
    >
      <Stack gap="12">
        {!only && (
          <Select
            label="계약한 매물"
            none="고르지 않음"
            size="m"
            value={picked}
            onChange={setPicked}
            options={listings}
            check={picked ? undefined : "계약한 매물을 골라 주세요"}
          />
        )}
        <Stack row gap="8" wrap>
          <DatePicker
            label="계약한 날"
            value={on}
            onChange={setOn}
            check={!on ? "계약한 날을 골라 주세요" : on > koreaToday() ? "오늘보다 뒤일 수 없습니다" : undefined}
          />
          <DatePicker
            label="잔금 치를 날"
            value={settles}
            onChange={setSettles}
            check={
              !settles ? "잔금 치를 날을 골라 주세요" : on && settles < on ? "계약한 날보다 앞일 수 없습니다" : undefined
            }
          />
        </Stack>
      </Stack>
    </ConfirmAction>
  );
}

function Close({ deal, record }: Acts) {
  const [why, setWhy] = useState<DealClosing>();
  return (
    <ConfirmAction
      danger
      label="의뢰 끝내기"
      title="이 의뢰를 끝낼까요?"
      effects={[
        "끝난 의뢰는 다시 열 수 없습니다. 회원이 새로 의뢰해야 합니다.",
        deal.side === "buy" ? "보낸 매물과 연락처 보기가 바로 닫힙니다." : "연락처 보기가 바로 닫힙니다.",
        ...(deal.contract ? ["중개 계약은 끝나는 날까지 이어집니다."] : []),
      ]}
      seen={deal.version}
      memo="메모"
      memoHelp="의뢰 담당과 관리자만 봅니다"
      memoOptional
      onConfirm={async (memo) => {
        if (why) await record(deal, { kind: "ended", reason: why }, "의뢰를 끝냈습니다", memo);
      }}
      refusal={dealRefusal}
    >
      <RadioCards
        label="끝내는 이유"
        value={why}
        onChange={setWhy}
        check={why ? undefined : "이유를 골라 주세요"}
        items={CLOSING}
      />
    </ConfirmAction>
  );
}

/** Ties the listing the agent made of a place its member never listed to the request. */
export function Listed({ deal, record, me }: Acts & { me: SessionInfo }) {
  const [address, setAddress] = useState("");
  const listingId = address.trim().match(/\/listings\/([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})/i)?.[1];
  return (
    <Stack gap="8" align="start">
      <Text typography="caption" color="tertiary">
        회원이 주소로 맡긴 곳입니다. 공짱에서 플랫폼중개법인의 매물로 올린 뒤에 여기에 적습니다.
      </Text>
      <ConfirmAction
        size="s"
        label={deal.listing_id ? "다른 매물로 바꾸기" : "올린 매물 적기"}
        confirm="적기"
        title="이 의뢰의 매물을 적을까요?"
        now={[["맡긴 곳", deal.conditions.site?.address ?? "주소 모름"]]}
        effects={["회원의 「내 의뢰」에 이 매물이 보입니다."]}
        seen={deal.version}
        onConfirm={async () => {
          if (listingId) await record(deal, { kind: "listed", listing_id: listingId }, "올린 매물을 적었습니다");
        }}
        refusal={(error) => dealRefusal(error, { not_offered: "플랫폼중개법인의 매물이 아니거나 지금 나와 있지 않습니다." })}
      >
        <TextField
          label="매물의 주소"
          help="공짱에서 그 매물을 열고 주소창의 주소를 붙여 넣으세요"
          value={address}
          onChange={setAddress}
          check={listingId ? undefined : `${me.gongzzang}/listings/ 로 시작하는 주소를 적어 주세요`}
        />
      </ConfirmAction>
    </Stack>
  );
}
