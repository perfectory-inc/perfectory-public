/** @jsxImportSource @perfectory/ui */
"use client";

import { formatArea, formatAreaM2 } from "@perfectory/korean";
import {
  Alert,
  Badge,
  InfoList,
  Panel,
  PanelName,
  PanelSection,
  SectionTabs,
  Stack,
  Table,
  Text,
  TextButton,
} from "@perfectory/ui";
import { mediaFileSrc } from "@perfectory/ui/photo-src";
import { useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { dayLabel } from "@/features/parcel/provider-values";
import { type ComplexDocumentFacts, type ComplexInfo, complexQuery } from "@/lib/api/complexes";
import {
  COMPLEX_VALUES_NAMESPACE,
  complexKindLabel,
  developmentStageLabel,
  lotSalesStatusLabel,
  stated,
} from "@/lib/complexes/wire-values";
import { formatAreaWide } from "@/lib/listings/format";
import { countText } from "@/lib/listings/use-listings";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { useMapStore } from "@/stores/map";
import { ReadPanel } from "../frame/read-panel";
import { ComplexListings, useComplexListingCount } from "./complex-listings";
import { Heart } from "./heart";
import { ShareButton } from "./share";
import { landPriceOf, TownDealsOf, townDealsQuery, useTown } from "./town-deals";

/** 산업단지 하나. */
export default function ComplexPanel({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("find.complex");
  const way = usePanelWay();
  return (
    <ReadPanel
      title={t("title")}
      way={way}
      read={useRead(complexQuery(id))}
      none={{ title: t("none"), what: t("noneWhat") }}
    >
      {(of) => <Sheet id={id} of={of} way={way} />}
    </ReadPanel>
  );
}

/** 원천이 말하지 않은 칸은 줄도 없어요. 조성률 0% 는 아직 시작하지 않았다는 답이에요. */
function Sheet({
  id,
  of,
  way,
}: {
  readonly id: string;
  readonly of: ComplexInfo;
  readonly way: ReturnType<typeof usePanelWay>;
}) {
  const t = useTranslations("find.complex");
  const tValues = useTranslations(COMPLEX_VALUES_NAMESPACE);
  const stage = developmentStageLabel(tValues, of.development_stage);
  const lotSales = lotSalesStatusLabel(tValues, of.lot_sales_status);
  const { land_use, management_zones, industries } = of.document_facts?.kinds ?? {};
  // 세는 것이 다른 두 표라 저마다 제 고시와 날짜를 달아요. 더하거나 한 표로 섞지 않아요.
  const areas = [land_use, management_zones].flatMap((area) =>
    area ? [[isZones(area) ? "zones" : "plan", area] as const] : [],
  );
  const words = wordsOf(of).filter(([, said]) => said !== undefined);
  const invited = stated(of.invited_industries_raw);
  const ids = [id, ...(of.part_complex_ids ?? [])];
  const tabs = [
    "listings" as const,
    "about" as const,
    "trades" as const,
    ...areas.map(([tab]) => tab),
    "industries" as const,
  ];
  return (
    <Panel
      title={complexKindLabel(tValues, of.kind) ?? t("title")}
      actions={
        <>
          <Heart head of="complex" id={id} />
          <ShareButton />
        </>
      }
      {...way}
    >
      <PanelSection>
        <Stack gap="16">
          <Stack gap="4">
            {stated(of.address_text) && (
              <Text typography="body-small" color="secondary">
                {of.address_text}
              </Text>
            )}
            <PanelName>{of.name}</PanelName>
          </Stack>
          {(stage || lotSales) && (
            <Stack row gap="8" wrap>
              {stage && <Badge>{stage}</Badge>}
              {lotSales && (
                <Badge color={of.lot_sales_status === "in_progress" ? "blue" : "grey"}>
                  {lotSales}
                </Badge>
              )}
            </Stack>
          )}
          <Facts ids={ids} area={of.area_m2} />
        </Stack>
      </PanelSection>
      <SectionTabs
        label={t("title")}
        items={tabs.map((tab) => ({ id: tab, label: t(`tab.${tab}`) }))}
      />
      <ComplexListings ids={ids} />
      <PanelSection id="about" title={t("tab.about")}>
        <Stack gap="24">
          <About of={of} />
          {words.map(([key, said]) => (
            <Stack key={key} gap="4">
              <Text as="p" typography="caption" color="tertiary">
                {t(key)}
              </Text>
              <Text as="p" typography="body-small" lines>
                {said}
              </Text>
            </Stack>
          ))}
        </Stack>
      </PanelSection>
      <Trades ids={ids} />
      {areas.map(([tab, area]) => (
        <PanelSection key={tab} id={tab} title={t(`tab.${tab}`)} side={<FromNotice of={area} />}>
          <Plan of={area} />
        </PanelSection>
      ))}
      <Industries
        read={industries}
        looked={!!of.document_facts}
        invited={invited}
        code={of.official_complex_code}
      />
    </Panel>
  );
}

function Trades({ ids }: { readonly ids: readonly string[] }) {
  return <TownDealsOf id="trades" town={useTown({ complexes: ids }, "factory")} />;
}

/** 머리의 세 칸: 단지 안이나 근처 공장의 땅값, 넓이, 나온 매물. */
function Facts({
  ids,
  area,
}: {
  readonly ids: readonly string[];
  readonly area: number | null | undefined;
}) {
  const t = useTranslations("find.complex");
  const pyeong = useMapStore((state) => state.pyeong);
  const cell = (value: string, title = t("landPrice")): [string, string] => [title, value];
  const deals = useRead(townDealsQuery({ complexes: ids }, { kind: "factory" }));
  const landPrice = deals.match<[string, string] | undefined>({
    waiting: () => cell(t("waiting")),
    // 못 읽었다는 말은 아래의 「실거래」가 해요.
    lost: () => undefined,
    read: (deals) => {
      const land = landPriceOf(deals);
      if (!land) return cell(t("unsaid"));
      const title = land.town
        ? t("landPriceOf", { town: land.town })
        : t(land.inside ? "landPriceInside" : "landPrice");
      return cell(t("perPyeong", { price: land.price }), title);
    },
  });
  const count = useComplexListingCount(ids);
  return (
    <InfoList
      look="cells"
      rows={[
        landPrice,
        [t("area"), area == null ? t("unsaid") : formatAreaWide(area, pyeong)],
        count && [t("listings.title"), t("listings.some", { count: countText(count) })],
      ]}
    />
  );
}

/** 정부가 그 단지를 보여 주는 화면. 로그인 없이 열려요. */
const COMPLEX_AT_PUBLISHER = "https://www.industryland.or.kr/il/danji/det/";

/** 고시에서 업종이 적힌 쪽과, 장부에 적힌 업종. 고시의 업종을 옮겨 적지는 않아요: 하나만 빠져도 안 되는 업종으로 읽혀요. */
function Industries({
  read,
  looked,
  invited,
  code,
}: {
  readonly read: Kinds["industries"];
  /** 이 단지의 고시를 읽었는지. 읽지 않았으면 찾지 못했다고 말하지 않아요. */
  readonly looked: boolean;
  readonly invited: string | undefined;
  readonly code: string;
}) {
  const t = useTranslations("find.complex");
  return (
    <PanelSection id="industries" title={t("tab.industries")}>
      <Stack gap="16" align="start">
        {invited && (
          <Text as="p" typography="body-small" lines>
            {invited}
          </Text>
        )}
        {looked && (
          <Stack gap="4">
            <Text as="h3" typography="body" strong>
              {t("industriesInNotice")}
            </Text>
            <Text as="p" typography="body-small">
              {t(industriesSaid(read))}
            </Text>
          </Stack>
        )}
        {read ? (
          <>
            <NewerNotice of={read.newer_unread_notice} holds="industries" />
            <NoticePages of={read} holds="industries" />
          </>
        ) : (
          <TextButton size="caption" href={COMPLEX_AT_PUBLISHER + code} newWindow>
            {t("atPublisher")}
          </TextButton>
        )}
        <Text as="p" typography="caption" color="tertiary">
          {t("askAgency")}
        </Text>
      </Stack>
    </PanelSection>
  );
}

type IndustriesExcerpt = NonNullable<Kinds["industries"]>["excerpt"];
/** 업종 발췌가 담은 쪽들. 쪽을 모두 적기 전에 만든 발췌는 한 쪽을 골라낸 것이라 없는 것으로 봐요. */
const pagesOf = (excerpt: IndustriesExcerpt) => excerpt?.pages ?? [];

const industriesSaid = (read: Kinds["industries"]) => {
  if (!read) return "industriesNotFound";
  return pagesOf(read.excerpt).length > 0 ? "industriesAtNotice" : "industriesNoPages";
};

const dayOf = (day: Parameters<typeof stated>[0]) => {
  const said = stated(day);
  return said && dayLabel(said);
};

function About({ of }: { readonly of: ComplexInfo }) {
  const t = useTranslations("find.complex");
  const progress = stated(of.development_progress_percent);
  const rows = [
    ["area", of.area_m2 == null ? undefined : formatArea(of.area_m2)],
    ["progress", progress && t("percent", { value: Number(progress) })],
    ["designated", dayOf(of.designated_date)],
    ["started", dayOf(of.construction_start_date)],
    ["completed", dayOf(of.completion_date)],
    ["period", stated(of.business_period_raw)?.split("~").map(dayLabel).join("~")],
    // The provider writes a 시군구 agency as `<시도>_<시군구>`.
    ["agency", stated(of.management_agency_name)?.replaceAll("_", " ")],
    ["developer", stated(of.developer_name)],
    ["code", of.official_complex_code],
  ] as const;
  return (
    <InfoList
      look="lines"
      rows={rows.map(([key, value]) => value !== undefined && [t(key), value])}
    />
  );
}

/** 단지를 설명하는 긴 글들. */
const wordsOf = (of: ComplexInfo) =>
  [
    ["law", stated(of.designation_basis_law_raw)],
    ["method", stated(of.development_method_raw)],
    ["purpose", stated(of.development_purpose_raw)],
  ] as const;

type Kinds = ComplexDocumentFacts["kinds"];
type PlanFacts = NonNullable<Kinds["land_use"]>;
/** 관리기본계획의 구역이에요. 토지이용계획의 용지와는 나누는 기준이 달라요. */
const isZones = (of: PlanFacts) => of.plan === "management_plan";

/** 사람이 적은 값이 아니라 고시문에서 기계가 읽은 값이에요. */
function FromNotice({ of }: { readonly of: PlanFacts }) {
  const t = useTranslations("find.complex.notice");
  return <Badge>{t(of.rows.length > 0 ? "extracted" : "unread")}</Badge>;
}

function NoticeName({ of }: { readonly of: PlanFacts["notice"] }) {
  const t = useTranslations("find.complex.notice");
  const date = of.notice_date ? dayLabel(of.notice_date) : t("undated");
  return (
    <Stack gap="4">
      {of.notice_title && (
        <Text as="p" typography="body-small">
          {of.notice_title}
        </Text>
      )}
      <Text as="p" typography="caption" color="secondary">
        {[of.notice_number, date].filter(Boolean).join(" · ")}
      </Text>
    </Stack>
  );
}

/** 아래에 보이는 것보다 새로 나왔지만 옮겨 적지 못한 고시. 옛 고시를 지금 것으로 알면 안 돼요. */
function NewerNotice({
  of,
  holds,
}: {
  readonly of: PlanFacts["newer_unread_notice"];
  readonly holds: "industries" | "plan";
}) {
  const t = useTranslations("find.complex.notice");
  if (!of) return null;
  const why =
    of.because === "unread" ? holds : of.because === "other_area" ? "otherArea" : "unsaid";
  return (
    <Stack gap="8" align="start">
      <Alert color="yellow" title={t("newer")}>
        {t(`newerWhy.${why}`)}
      </Alert>
      <NoticeName of={of} />
      {of.url && (
        <TextButton size="caption" href={of.url} newWindow>
          {t("newerAtPublisher")}
        </TextButton>
      )}
    </Stack>
  );
}

/** 이어지는 쪽끼리 묶은 처음과 끝. */
function runsOf(pages: readonly number[]): [first: number, last: number][] {
  const runs: [number, number][] = [];
  for (const page of pages) {
    const run = runs.at(-1);
    if (run?.[1] === page - 1) run[1] = page;
    else runs.push([page, page]);
  }
  return runs;
}

/** 값이 적힌 고시의 이름과, 거기서 그 쪽만 떼어 낸 PDF. 앞뒤 조건은 다른 쪽에 있을 수 있어서 고시 전체로 가는 길을 함께 둬요. */
function NoticePages({
  of: { notice, excerpt },
  holds,
}: {
  readonly of: Pick<PlanFacts, "notice" | "excerpt"> | NonNullable<Kinds["industries"]>;
  readonly holds: "industries" | "plan" | "zones";
}) {
  const t = useTranslations("find.complex.notice");
  const runs = !excerpt
    ? []
    : holds !== "industries"
      ? [[excerpt.first_page, excerpt.last_page] as const]
      : runsOf(pagesOf(excerpt));
  return (
    <Stack gap="8" align="start">
      <NoticeName of={notice} />
      {excerpt && runs.length > 0 && (
        <>
          <TextButton
            size="caption"
            href={mediaFileSrc(parcelMediaStore(), { ...excerpt, media_format: "pdf" })}
            newWindow
          >
            {t(`excerpt.${holds}`, {
              pages: runs
                .map(([first, last]) => (first === last ? first : `${first}–${last}`))
                .join(", "),
            })}
          </TextButton>
          {/* 업종은 빠진 것이 있을 수 있다고 제목 아래에서 이미 말해요. */}
          {(holds !== "industries" || runs.length > 1) && (
            <Text as="p" typography="caption" color="tertiary">
              {t(holds === "industries" ? "gathered" : "whole")}
            </Text>
          )}
        </>
      )}
      {notice.url && (
        <TextButton size="caption" href={notice.url} newWindow>
          {t("atPublisher")}
        </TextButton>
      )}
    </Stack>
  );
}

function Plan({ of }: { readonly of: PlanFacts }) {
  const t = useTranslations("find.complex.notice");
  const { rows, total_m2 } = of;
  // 고시가 장부보다 새것이면 전체 면적은 위에서 장부의 것과 나란히 보여요.
  const total: PlanFacts["rows"] =
    of.standing === "official" && total_m2 != null
      ? [{ label: t("total"), area_m2: total_m2 }]
      : [];
  return (
    <Stack gap="16" align="start">
      <NewerNotice of={of.newer_unread_notice} holds="plan" />
      <Ahead of={of} />
      {rows.length > 0 ? (
        <Table
          label={t(isZones(of) ? "zones" : "plan")}
          rows={[...rows, ...total]}
          rowKey={(_, at) => at}
          columns={[
            {
              title: t(isZones(of) ? "zone" : "use"),
              rowHeader: true,
              cell: ({ parent, label }) => [parent, label].filter(Boolean).join(" · "),
            },
            {
              title: t("area"),
              align: "end",
              nowrap: true,
              cell: ({ area_m2 }) => formatAreaM2(area_m2),
            },
            ...(rows.some(({ ratio_pct }) => ratio_pct != null)
              ? [
                  {
                    title: t("ratio"),
                    align: "end" as const,
                    nowrap: true,
                    cell: ({ ratio_pct }: PlanFacts["rows"][number]) =>
                      ratio_pct == null ? "" : t("percent", { value: ratio_pct }),
                  },
                ]
              : []),
          ]}
        />
      ) : (
        <Text as="p" typography="body-small" color="tertiary">
          {t("unreadWhat")}
        </Text>
      )}
      {isZones(of) && (
        <Text as="p" typography="caption" color="tertiary">
          {t("zonesWhat")}
        </Text>
      )}
      <NoticePages of={of} holds={isZones(of) ? "zones" : "plan"} />
    </Stack>
  );
}

/** 고시가 공식 장부보다 새것이면 두 면적을 날짜와 함께 나란히 보여요. 장부가 따라오면 저절로 없어져요. */
function Ahead({ of }: { readonly of: PlanFacts }) {
  const t = useTranslations("find.complex.notice");
  if (of.standing !== "newer_than_official" || !of.register || of.total_m2 == null) return null;
  const date = dayLabel(of.notice.notice_date ?? "");
  return (
    <Stack gap="12">
      <Alert>{t("ahead", { notice: of.notice.notice_number ?? t("notice"), date })}</Alert>
      <InfoList
        look="lines"
        rows={[
          [t("noticeTotal", { date }), formatAreaM2(of.total_m2)],
          [
            t("registerTotal", { date: dayLabel(of.register.as_of) }),
            formatAreaM2(of.register.area_m2),
          ],
        ]}
      />
    </Stack>
  );
}
