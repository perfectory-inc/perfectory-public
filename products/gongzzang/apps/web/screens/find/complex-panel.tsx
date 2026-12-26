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
import { useQuery } from "@tanstack/react-query";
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
import { mediaFileSrc } from "@/lib/media/photo-src";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { useMapStore } from "@/stores/map";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { ComplexListings, useComplexListingCount } from "./complex-listings";
import { Heart } from "./heart";
import { ShareButton } from "./share";
import { landPriceOf, TownDealsOf, useTown, useTownDeals } from "./town-deals";

/** 산업단지 하나. 원천이 말하지 않은 칸은 줄도 없어요. 조성률 0% 는 아직 시작하지 않았다는 답이에요. */
export default function ComplexPanel({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("find.complex");
  const tValues = useTranslations(COMPLEX_VALUES_NAMESPACE);
  const way = usePanelWay();
  const read = useQuery(complexQuery(id));
  const of = read.data;
  if (!of) {
    return (
      <WaitingPanel
        title={t("title")}
        way={way}
        read={waitOn(read)}
        none={{ title: t("none"), what: t("noneWhat") }}
      />
    );
  }
  const stage = developmentStageLabel(tValues, of.development_stage);
  const lotSales = lotSalesStatusLabel(tValues, of.lot_sales_status);
  const plan = of.document_facts?.kinds.land_use_area;
  const planTab = plan && isZones(plan) ? "zones" : "plan";
  const industries = of.document_facts?.kinds.invited_industry;
  const words = wordsOf(of).filter(([, said]) => said !== undefined);
  const invited = stated(of.invited_industries_raw);
  const ids = [id, ...(of.part_complex_ids ?? [])];
  const tabs = [
    "listings" as const,
    "about" as const,
    "trades" as const,
    plan && ("plan" as const),
    !!(invited || industries?.facts.length) && ("industries" as const),
  ].filter((tab) => typeof tab === "string");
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
        items={tabs.map((tab) => ({ id: tab, label: t(`tab.${tab === "plan" ? planTab : tab}`) }))}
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
      {plan && (
        <PanelSection id="plan" title={t(`tab.${planTab}`)} side={<FromNotice of={plan} />}>
          <Plan of={plan} />
        </PanelSection>
      )}
      <Industries of={industries} invited={invited} />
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
  const deals = useTownDeals({ complexes: ids }, { kind: "factory" });
  const land = landPriceOf(deals.data);
  const unknown = deals.isPending ? "waiting" : deals.isLoadingError ? "lost" : "unsaid";
  const count = useComplexListingCount(ids);
  return (
    <InfoList
      look="cells"
      rows={[
        [
          land?.town
            ? t("landPriceOf", { town: land.town })
            : t(land?.inside ? "landPriceInside" : "landPrice"),
          land ? t("perPyeong", { price: land.price }) : t(unknown),
        ],
        [t("area"), area == null ? t("unsaid") : formatAreaWide(area, pyeong)],
        count && [t("listings.title"), t("listings.some", { count: countText(count) })],
      ]}
    />
  );
}

/** 고시문에서 읽은 업종과, 장부에 적힌 업종. */
function Industries({
  of,
  invited,
}: {
  readonly of: Kinds["invited_industry"];
  readonly invited: string | undefined;
}) {
  const t = useTranslations("find.complex");
  const read = of?.facts.length ? of : null;
  if (!invited && !read) return null;
  return (
    <PanelSection
      id="industries"
      title={t("tab.industries")}
      side={read && <FromNotice of={read} />}
    >
      <Stack gap="16">
        {read && (
          <Stack row gap="8" wrap>
            {read.facts.map(({ value }) => (
              <Badge key={value.ksic_division}>
                {t("industry", { name: value.ksic_name, code: value.ksic_division })}
              </Badge>
            ))}
          </Stack>
        )}
        {read && <Original of={read} />}
        {invited && (
          <Text as="p" typography="body-small" lines>
            {invited}
          </Text>
        )}
        <Text as="p" typography="caption" color="tertiary">
          {t("askAgency")}
        </Text>
      </Stack>
    </PanelSection>
  );
}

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
type PlanFacts = NonNullable<Kinds["land_use_area"]>;
/** 관리기본계획의 구역이에요. 토지이용계획의 용지와는 나누는 기준이 달라요. */
const isZones = (of: PlanFacts) => of.plan === "management_plan";
type Notice = Pick<PlanFacts, "source"> & {
  readonly facts: readonly { readonly page_number: number }[];
};

/** 사람이 적은 값이 아니라 고시문에서 기계가 읽은 값이에요. */
function FromNotice({ of }: { readonly of: Notice }) {
  const t = useTranslations("find.complex.notice");
  return <Badge>{t(of.facts.length > 0 ? "extracted" : "unread")}</Badge>;
}

/** 값을 읽은 고시와 쪽. PDF 는 그 쪽에서 열려요. */
function Original({ of: { source, facts } }: { readonly of: Notice }) {
  const t = useTranslations("find.complex.notice");
  const pages = [...new Set(facts.map((fact) => fact.page_number))].sort((a, b) => a - b);
  const [first] = pages;
  const last = pages.at(-1);
  const at =
    first !== undefined &&
    last !== undefined &&
    (first === last ? t("page", { page: first }) : t("pages", { first, last }));
  const label = [source.notice_number, dayLabel(source.notice_date ?? ""), at]
    .filter(Boolean)
    .join(" · ");
  const page = source.media_format === "pdf" && first !== undefined ? `#page=${first}` : "";
  return (
    <TextButton
      size="caption"
      href={`${mediaFileSrc(parcelMediaStore(), source)}${page}`}
      newWindow
    >
      {t("original", { label })}
    </TextButton>
  );
}

function Plan({ of }: { readonly of: PlanFacts }) {
  const t = useTranslations("find.complex.notice");
  return (
    <Stack gap="16" align="start">
      <Ahead of={of} />
      {of.facts.length > 0 ? (
        <Table
          label={t(isZones(of) ? "zones" : "plan")}
          rows={of.facts}
          rowKey={(_, at) => at}
          columns={[
            {
              title: t(isZones(of) ? "zone" : "use"),
              rowHeader: true,
              cell: ({ value }) => [value.parent, value.label].filter(Boolean).join(" · "),
            },
            {
              title: t("area"),
              align: "end",
              nowrap: true,
              cell: ({ value }) => formatAreaM2(value.area_m2),
            },
            {
              title: t("ratio"),
              align: "end",
              nowrap: true,
              cell: ({ value }) =>
                value.ratio_pct == null ? "" : t("percent", { value: value.ratio_pct }),
            },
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
      <Original of={of} />
    </Stack>
  );
}

/** 고시가 공식 장부보다 새것이면 두 면적을 날짜와 함께 나란히 보여요. 장부가 따라오면 저절로 없어져요. */
function Ahead({ of }: { readonly of: PlanFacts }) {
  const t = useTranslations("find.complex.notice");
  if (of.standing !== "newer_than_official" || !of.register || of.total_m2 == null) return null;
  const date = dayLabel(of.source.notice_date ?? "");
  return (
    <Stack gap="12">
      <Alert>{t("ahead", { notice: of.source.notice_number ?? t("notice"), date })}</Alert>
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
