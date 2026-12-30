/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPrice } from "@perfectory/korean";
import {
  Accordion,
  Badge,
  Button,
  InfoList,
  Panel,
  PanelSection,
  SectionTabs,
  Stack,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { partition } from "es-toolkit";
import { useTranslations } from "next-intl";
import { courtAuction } from "@/features/parcel/facts/court-auction";
import { useCourtDetails } from "@/features/parcel/facts/court-auction/details";
import { publicAuction } from "@/features/parcel/facts/public-auction";
import { useOnbidDetails } from "@/features/parcel/facts/public-auction/details";
import type { SaleDetails } from "@/features/parcel/sale-parts";
import { useReceivedWords, useWaitWords } from "@/features/parcel/sale-words";
import {
  type CourtSale,
  courtSales,
  type OnbidSale,
  ofAppraisal,
  onbidSales,
  type Sale,
} from "@/features/parcel/sales";
import { useAddresses } from "@/lib/api/use-addresses";
import { onbidMediaSrc, parcelMediaStore } from "@/lib/media/parcel-media";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import type { OfParcel } from "@/lib/parcels/place";
import { Photos } from "@/parts/photos";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { ShareButton } from "./share";

const PNU_LENGTH = 19;

/** 경매나 공매로 나온 것 하나. */
export default function SalePanel(of: OfParcel): React.ReactElement {
  return of.id.slice(PNU_LENGTH).startsWith("-court-") ? <Court {...of} /> : <Onbid {...of} />;
}

function Court({ id, place }: OfParcel) {
  const t = useTranslations("find.sale");
  const way = usePanelWay();
  const pnu = id.slice(0, PNU_LENGTH);
  const read = useQuery(courtAuction.query(pnu));
  const sale = courtSales(pnu, read.data ?? null).find((one) => one.id === id);
  if (!sale) {
    const wait = waitOn(read, place === undefined);
    return <WaitingPanel title={t("way.court")} way={way} read={wait} />;
  }
  return (
    <CourtSheet sale={sale} pnu={place?.current_code ?? pnu} receivedOn={read.data?.receivedOn} />
  );
}

type SheetProps<Of extends Sale> = {
  readonly sale: Of;
  readonly pnu: string;
  readonly receivedOn: string | undefined;
};

function CourtSheet({ sale, ...rest }: SheetProps<CourtSale>) {
  // 법원 누리집은 주소로 물건을 열 수 없어요. 법원과 사건번호로 찾아요.
  const number = [sale.rounds[0].court_name, sale.number].filter(Boolean).join(" ");
  return <Sheet sale={sale} number={number} details={useCourtDetails(sale)} {...rest} />;
}

function Onbid({ id, place }: OfParcel) {
  const t = useTranslations("find.sale");
  const way = usePanelWay();
  const pnu = id.slice(0, PNU_LENGTH);
  const read = useQuery(publicAuction.query(pnu));
  const sale = onbidSales(pnu, read.data).find((one) => one.id === id);
  if (!sale) {
    const wait = waitOn(read, place === undefined);
    return <WaitingPanel title={t("way.onbid")} way={way} read={wait} />;
  }
  return (
    <OnbidSheet sale={sale} pnu={place?.current_code ?? pnu} receivedOn={read.data?.receivedOn} />
  );
}

function OnbidSheet({ sale, ...rest }: SheetProps<OnbidSale>) {
  return <Sheet sale={sale} number={sale.number ?? ""} details={useOnbidDetails(sale)} {...rest} />;
}

const SITE = {
  court: "https://www.courtauction.go.kr/",
  onbid: "https://www.onbid.co.kr/",
} as const;

/** 온비드에서 그 회차의 물건을 바로 여는 주소. 번호 넷이 다 있어야 열려요. */
function onbidItemAt({ onbid_cltr_no, onbid_pbanc_no, pbct_no, pbct_cdtn_no }: OnbidSale["at"]) {
  if (!onbid_cltr_no || !onbid_pbanc_no || !pbct_no || !pbct_cdtn_no) return null;
  const at = new URLSearchParams({
    onbidCltrno: String(onbid_cltr_no),
    onbidPbancNo: String(onbid_pbanc_no),
    pbctNo: String(pbct_no),
    pbctCdtnNo: String(pbct_cdtn_no),
  });
  return `${SITE.onbid}op/cltrpbancinf/cltrdtl/CltrDtlController/mvmnCltrDtl.do?${at}`;
}

function Sheet({
  sale,
  number,
  details,
  pnu,
  receivedOn,
}: SheetProps<Sale> & {
  /** 원래 누리집에서 찾을 때 쓰는 번호. */
  readonly number: string;
  readonly details: SaleDetails;
}) {
  const t = useTranslations("find.sale");
  const [address] = useAddresses([pnu]);
  const waits = useWaitWords();
  const received = useReceivedWords();
  const { way } = sale;
  const copy = () =>
    navigator.clipboard
      .writeText(number)
      .then(() => toast(t(`copied.${way}`)))
      .catch(() => toast(t("copyFailed"), { done: false }));
  const parts = (["days", "rights", "items"] as const).filter((part) => details[part]);
  const tabs = [...parts, ...(details.record.length > 0 ? (["record"] as const) : [])];
  const share = ofAppraisal(sale);
  const itemAt = sale.way === "onbid" ? onbidItemAt(sale.at) : null;
  // 원천이 사진 목록에 넣은 PDF 는 그림으로 그릴 수 없어서 서류로 열어요.
  const [scans, photos] = partition(details.photos, ({ media_format }) => media_format === "pdf");
  const papers = [
    ...details.papers,
    ...scans.map((file, at): SaleDetails["papers"][number] => ({
      name: file.title || t("scan", { number: at + 1 }),
      href: onbidMediaSrc(file),
    })),
  ];
  return (
    <Panel
      title={t(`way.${way}`)}
      actions={<ShareButton />}
      footer={
        <>
          <Button size="l" color="neutral" variant="weak" onPress={() => void copy()}>
            {t("copy")}
          </Button>
          <Button
            block
            size="l"
            onPress={() => window.open(itemAt ?? SITE[way], "_blank", "noopener")}
          >
            {t(itemAt ? "site.onbidItem" : `site.${way}`)}
          </Button>
        </>
      }
      {...usePanelWay()}
    >
      <Photos store={parcelMediaStore()} photos={photos} name={t(`photos.${way}`)} />
      <PanelSection>
        <Stack gap="16">
          <Stack gap="4">
            <Text typography="body-small" color="secondary">
              {details.address ?? address}
            </Text>
            <Text as="h2" typography="title">
              {sale.minimum === null
                ? t("minimumUnsaid")
                : t("minimum", { price: formatPrice(sale.minimum) })}
            </Text>
            {sale.appraisal !== null && (
              <Text typography="body-small" color="tertiary">
                {[
                  t("appraisal", { price: formatPrice(sale.appraisal) }),
                  share !== null && t("ofAppraisal", { percent: share }),
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </Text>
            )}
          </Stack>
          <Stack row gap="8" wrap>
            <Badge color={sale.wait ? "blue" : "yellow"}>{waits(sale.wait)}</Badge>
            {[...new Set(details.marks)].map((mark) => (
              <Badge key={mark}>{mark}</Badge>
            ))}
          </Stack>
          <InfoList look="cells" rows={details.glance} />
          <Text typography="caption" color="tertiary">
            {number}
          </Text>
        </Stack>
      </PanelSection>
      <SectionTabs
        label={t(`way.${way}`)}
        items={tabs.map((id) => ({ id, label: t(`tab.${id}`) }))}
      />
      {parts.map((part) => (
        <PanelSection key={part} id={part} title={t(`title.${part}`)}>
          {details[part]}
        </PanelSection>
      ))}
      {details.record.length > 0 && (
        <PanelSection id="record" title={t("title.record")}>
          <Accordion items={details.record} />
        </PanelSection>
      )}
      {papers.length > 0 && (
        <PanelSection title={t("papers")}>
          <Stack gap="12" align="start">
            {papers.map(({ name, href, note }) => (
              <Stack key={href ?? name} gap="4" align="start">
                {href ? (
                  <TextButton size="body-small" href={href} newWindow>
                    {name}
                  </TextButton>
                ) : (
                  <Text typography="body-small">{name}</Text>
                )}
                {note && (
                  <Text typography="caption" color="tertiary">
                    {note}
                  </Text>
                )}
              </Stack>
            ))}
          </Stack>
        </PanelSection>
      )}
      <PanelSection>
        <Text as="p" typography="caption" color="tertiary">
          {received(way, receivedOn)}
        </Text>
      </PanelSection>
    </Panel>
  );
}
