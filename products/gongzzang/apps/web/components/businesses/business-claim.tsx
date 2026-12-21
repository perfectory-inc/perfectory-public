"use client";

import { Button, Input, Label } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { type AgentDraft, AgentFields, readyAgent } from "@/components/businesses/agent-fields";
import { claimRefusal } from "@/lib/members/brokerages";
import {
  BUSINESS_STANDING_QUERY_KEY,
  BUSINESSES_QUERY_KEY,
  type BusinessClaimState,
  CERTIFICATE_ACCEPT,
  claimBusiness,
  fetchMyBusinessStanding,
  formatBusinessNo,
  uploadBusinessCertificate,
} from "@/lib/members/businesses";
import { identityRefusal, identityToken, verifyIdentity } from "@/lib/members/identity";

/** 확인 중인 신청이 있는 동안 다시 읽는 간격. 주소 확인은 몇 분 걸려요. */
const CHECKING_REFETCH_MS = 5_000;

const STATE_KEY = {
  checking: "checking",
  joined: "joined",
  broker_office: "brokerOffice",
  represented: "represented",
  address_unchecked: "addressUnchecked",
  named_in_building: "namedInBuilding",
  delegated: "delegated",
  refused: "refused",
} as const satisfies Record<BusinessClaimState["state"], string>;

/** 칸이 흐리게 읽혔으면 그 아래 확인 요청의 id. */
function unsureNoteId(unsure: string[], field: string, id: string): string | undefined {
  return unsure.includes(field) ? id : undefined;
}

/** 흐리게 읽힌 칸(`unsure` 에 `field` 가 있음) 아래의 확인 요청. */
function UnsureNote({
  unsure,
  field,
  id,
}: {
  unsure: string[];
  field: string;
  id: string;
}): React.ReactElement | null {
  const t = useTranslations("business");
  if (!unsure.includes(field)) return null;
  return (
    <p id={id} className="text-xs font-medium text-[var(--color-error)]">
      {t("certificate.unsure")}
    </p>
  );
}

/** 내 사업자, 최근 신청의 결과와 사업자 인증 신청 폼. 확인 중이면 끝날 때까지 다시 읽어요. */
export function BusinessClaim(): React.ReactElement {
  const t = useTranslations("business");
  const tIdentity = useTranslations("identity");
  const queryClient = useQueryClient();
  const standing = useQuery({
    queryKey: BUSINESS_STANDING_QUERY_KEY,
    queryFn: fetchMyBusinessStanding,
    refetchInterval: (query) =>
      query.state.data?.claims.some((claim) => claim.state === "checking")
        ? CHECKING_REFETCH_MS
        : false,
  });
  const [businessNo, setBusinessNo] = useState("");
  const [startDate, setStartDate] = useState("");
  const [tradeName, setTradeName] = useState("");
  const [address, setAddress] = useState("");
  const [mainSector, setMainSector] = useState("");
  const [mainItem, setMainItem] = useState("");
  const [corpNo, setCorpNo] = useState("");
  const [unsure, setUnsure] = useState<string[]>([]);
  const [refusal, setRefusal] = useState<string | null>(null);
  const [certificateNote, setCertificateNote] = useState<string | null>(null);
  // Null: the member is the 대표 themself.
  const [agent, setAgent] = useState<AgentDraft | null>(null);
  const ready = agent && readyAgent(agent);

  const read = useMutation({
    mutationFn: uploadBusinessCertificate,
    onMutate: () => setCertificateNote(null),
    onSuccess: (reading) => {
      // What was read fills the fields; the person checks it against the certificate before claiming.
      if (reading.business_no) setBusinessNo(formatBusinessNo(reading.business_no));
      if (reading.start_date) setStartDate(reading.start_date);
      if (reading.trade_name) setTradeName(reading.trade_name);
      if (reading.address) setAddress(reading.address);
      // The first 업태·종목 is the main one the tax office keeps.
      setMainSector(reading.sectors[0] ?? "");
      setMainItem(reading.items[0] ?? "");
      setUnsure(reading.unsure);
      setCertificateNote(t(reading.business_no ? "certificate.read" : "certificate.unread"));
    },
    onError: async (error) =>
      setCertificateNote((await claimRefusal(error)) ?? t("certificate.error")),
  });

  const claim = useMutation({
    mutationFn: async (verification: Promise<string | null>) =>
      claimBusiness(
        { businessNo, startDate, tradeName, address, mainSector, mainItem, corpNo },
        await identityToken(verification),
        ready ?? undefined,
      ),
    onMutate: () => setRefusal(null),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: BUSINESSES_QUERY_KEY }),
    onError: async (error) => {
      const stopped = identityRefusal(error);
      setRefusal(stopped ? tIdentity(stopped) : ((await claimRefusal(error)) ?? t("claim.error")));
    },
  });

  function submit(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    // The verification window opens in the click itself, or the browser blocks it.
    claim.mutate(verifyIdentity());
  }

  if (standing.isLoading) {
    return <p className="text-sm text-[var(--color-muted)]">{t("loading")}</p>;
  }
  if (standing.isError || !standing.data) {
    return <p className="text-sm text-[var(--color-error)]">{t("loadError")}</p>;
  }
  const { businesses, claims } = standing.data;
  const latest = claims[0];

  return (
    <div className="flex flex-col gap-8">
      {businesses.length > 0 && (
        <section aria-labelledby="business-verified">
          <h3 id="business-verified" className="font-semibold text-[var(--color-ink)]">
            {t("verified")}
          </h3>
          <ul className="mt-3 flex flex-col gap-2">
            {businesses.map((membership) => (
              <li
                key={membership.business_id}
                className="rounded-[var(--radius-md)] border border-[var(--color-hairline)] px-4 py-3 text-sm"
              >
                {formatBusinessNo(membership.business_no)}
              </li>
            ))}
          </ul>
        </section>
      )}

      {latest && (
        <p
          role="status"
          className={
            latest.state === "broker_office"
              ? "text-sm text-[var(--color-error)]"
              : "text-sm text-[var(--color-ink)]"
          }
        >
          {t(`state.${STATE_KEY[latest.state]}`, { tradeName: latest.trade_name })}
        </p>
      )}

      <form onSubmit={submit} className="flex flex-col gap-4" noValidate>
        <p className="text-sm text-[var(--color-muted)]">{t("claim.identity")}</p>
        <p className="text-sm text-[var(--color-muted)]">{t("claim.asWritten")}</p>
        <div className="flex flex-col gap-1.5">
          <label className="inline-block cursor-pointer text-sm underline">
            {read.isPending ? t("certificate.reading") : t("certificate.upload")}
            <input
              type="file"
              accept={CERTIFICATE_ACCEPT}
              className="sr-only"
              disabled={read.isPending}
              onChange={(event) => {
                const file = event.target.files?.[0];
                if (file) read.mutate(file);
                event.target.value = "";
              }}
            />
          </label>
          {certificateNote && (
            <p role="status" className="text-sm text-[var(--color-muted)]">
              {certificateNote}
            </p>
          )}
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="business-no">{t("claim.businessNo")}</Label>
          <Input
            id="business-no"
            aria-describedby={unsureNoteId(unsure, "business_no", "business-no-unsure")}
            inputMode="numeric"
            required
            placeholder="000-00-00000"
            value={businessNo}
            onChange={(event) => setBusinessNo(event.target.value)}
          />
          <UnsureNote unsure={unsure} field="business_no" id="business-no-unsure" />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="business-start">{t("claim.startDate")}</Label>
          <Input
            id="business-start"
            aria-describedby={unsureNoteId(unsure, "start_date", "business-start-unsure")}
            type="date"
            required
            value={startDate}
            onChange={(event) => setStartDate(event.target.value)}
          />
          <UnsureNote unsure={unsure} field="start_date" id="business-start-unsure" />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="business-trade-name">{t("claim.tradeName")}</Label>
          <Input
            id="business-trade-name"
            aria-describedby={unsureNoteId(unsure, "trade_name", "business-trade-name-unsure")}
            required
            maxLength={200}
            value={tradeName}
            onChange={(event) => setTradeName(event.target.value)}
          />
          <UnsureNote unsure={unsure} field="trade_name" id="business-trade-name-unsure" />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="business-address">{t("claim.address")}</Label>
          <Input
            id="business-address"
            aria-describedby={unsureNoteId(unsure, "address", "business-address-unsure")}
            required
            maxLength={300}
            autoComplete="off"
            value={address}
            onChange={(event) => setAddress(event.target.value)}
          />
          <UnsureNote unsure={unsure} field="address" id="business-address-unsure" />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="business-main-sector">{t("claim.mainSector")}</Label>
          <Input
            id="business-main-sector"
            aria-describedby={unsureNoteId(unsure, "sectors", "business-main-sector-unsure")}
            maxLength={100}
            autoComplete="off"
            value={mainSector}
            onChange={(event) => setMainSector(event.target.value)}
          />
          <UnsureNote unsure={unsure} field="sectors" id="business-main-sector-unsure" />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="business-main-item">{t("claim.mainItem")}</Label>
          <Input
            id="business-main-item"
            aria-describedby={unsureNoteId(unsure, "items", "business-main-item-unsure")}
            maxLength={100}
            autoComplete="off"
            value={mainItem}
            onChange={(event) => setMainItem(event.target.value)}
          />
          <UnsureNote unsure={unsure} field="items" id="business-main-item-unsure" />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="business-corp-no">{t("claim.corpNo")}</Label>
          <Input
            id="business-corp-no"
            inputMode="numeric"
            maxLength={14}
            autoComplete="off"
            value={corpNo}
            onChange={(event) => setCorpNo(event.target.value)}
          />
        </div>
        <AgentFields draft={agent} onChange={setAgent} />
        {refusal && (
          <div role="alert" className="flex flex-col gap-1 text-sm text-[var(--color-error)]">
            <p>{refusal}</p>
            <p className="text-[var(--color-muted)]">{t("claim.staffHelp")}</p>
          </div>
        )}
        <Button
          type="submit"
          disabled={
            claim.isPending ||
            businessNo.trim() === "" ||
            startDate === "" ||
            tradeName.trim() === "" ||
            address.trim() === "" ||
            (agent !== null && !ready)
          }
        >
          {t("claim.submit")}
        </Button>
      </form>
    </div>
  );
}
