/** @jsxImportSource @perfectory/ui */
import { formatPrice } from "@perfectory/korean";
import { Stack, Text } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { onbidMediaSrc } from "@/lib/media/parcel-media";
import { Dated, Group, Records, UNSAID } from "../../fact";
import { dayLabel, day as dayOf } from "../../provider-values";
import { type SaleDetails, SourceTable, Written } from "../../sale-parts";
import type { CourtSale } from "../../sales";
import type { CourtAuctionRound } from "./court-auction";

type Translate = ReturnType<typeof useTranslations<"parcel.courtAuction">>;
type Detail = CourtAuctionRound["detail"];

const money = (won: number | null | undefined) => (won ? formatPrice(won) : null);
const joined = (...said: (string | number | null | undefined | false)[]) =>
  said.filter(Boolean).join(" · ");

/** A day and the court's `1000`, as `10:00`. */
const at = (day: string | null | undefined, time: string | null | undefined) =>
  [dayOf(day), time?.replace(/^(\d{2})(\d{2})$/, "$1:$2")].filter(Boolean).join(" ");

/** One item of the court's, in the site's words; a code shows the name the site gives it. People are named as the site writes them. */
export function useCourtDetails({ rounds, day, failed }: CourtSale): SaleDetails {
  const t = useTranslations("parcel.courtAuction");
  const [round] = rounds;
  const detail = round.detail;
  const spec = detail.spec;
  const here = [
    ...new Set(rounds.flatMap((one) => one.print_address_raw ?? one.building_name ?? [])),
  ];
  const kept = spec?.deposit_rate_percent;
  const report = detail.appraisal?.report;
  return {
    address: here[0] ?? null,
    photos: detail.photos ?? [],
    marks: [spec?.item_usage_name, spec?.bid_kind_name].filter((mark) => mark != null),
    glance: [
      [t("saleDate"), dayLabel(day)],
      [t("failedBids"), failed == null ? UNSAID : t("failedBidsCount", { count: failed })],
      [t("detail.depositRate"), kept ? t("detail.depositRateValue", { rate: kept }) : UNSAID],
    ],
    days: <Days t={t} round={round} detail={detail} />,
    rights: rights(t, detail),
    items: <Items t={t} here={here} round={round} detail={detail} />,
    record: record(t, detail),
    papers: report
      ? [{ name: t("detail.appraisalReport"), href: onbidMediaSrc(report), note: t("somePages") }]
      : [],
  };
}

function Days({ t, round, detail }: { t: Translate; round: CourtAuctionRound; detail: Detail }) {
  const schedule = detail.schedule ?? [];
  const changes = detail.notice_changes ?? [];
  const about = detail.case;
  const notice = detail.dividend_notice;
  return (
    <Stack gap="24">
      {changes.length > 0 && (
        <Group title={t("detail.noticeChanges")}>
          <Dated
            of={changes.map(({ list, change_date, change_text }) => ({
              day: change_date ?? UNSAID,
              value: t(
                list === "correction" ? "detail.noticeCorrection" : "detail.noticeCancellation",
              ),
              notes: [change_text],
            }))}
          />
        </Group>
      )}
      <SourceTable
        label={t("detail.schedule")}
        heads={[
          t("detail.scheduleDate"),
          t("detail.scheduleMinimum"),
          t("detail.scheduleResult"),
          t("detail.scheduleKind"),
          t("detail.schedulePlace"),
        ]}
        rows={schedule.map((step) => [
          at(step.schedule_date, step.schedule_time_raw),
          money(step.minimum_bid_price_krw),
          step.result_name,
          step.schedule_kind_name,
          step.schedule_place,
        ])}
      />
      <Written
        rows={[
          [t("saleDate"), at(round.sale_date, round.sale_time_raw)],
          [t("salePlace"), round.sale_place],
          [t("saleAmount"), money(round.sale_amount_krw)],
          [t("detail.saleDecisionDate"), dayOf(detail.spec?.sale_decision_date)],
          [
            t("detail.dividendDeadline"),
            dayOf(about?.dividend_demand_deadline ?? notice?.deadline_date),
          ],
          [t("detail.dividendNoticeDate"), dayOf(notice?.notice_date)],
          [t("detail.caseName"), about?.case_name],
          [t("detail.caseReceived"), dayOf(about?.case_received_date)],
          [t("detail.commencement"), dayOf(about?.commencement_date)],
          [t("detail.claim"), money(about?.claim_amount_krw)],
        ]}
      />
    </Stack>
  );
}

/** What comes with it when it is bought: the court's 매각물건명세서 and 현황조사서. Null when it holds neither. */
function rights(t: Translate, detail: Detail) {
  const spec = detail.spec;
  const survey = detail.survey;
  const written: [string, string | null | undefined][] = [
    [t("detail.firstRank"), spec?.first_rank_setting],
    [t("detail.assumedRights"), spec?.assumed_rights],
    [t("detail.superficies"), spec?.superficies],
    [t("detail.specRemarks"), spec?.spec_remarks],
    [t("detail.specWritten"), dayOf(spec?.spec_written_date)],
  ];
  const told = written.some(([, value]) => value);
  if (!told && !survey) return null;
  return (
    <Stack gap="24">
      {told && (
        <Group title={t("detail.spec")}>
          <Written rows={written} />
        </Group>
      )}
      {survey && (
        <Group title={t("detail.survey")}>
          <Written
            rows={[
              [
                t("detail.surveyedAt"),
                (survey.surveyed_raw ?? "")
                  .split("^")
                  .filter((part) => part.trim() !== "")
                  .join(", "),
              ],
              [t("detail.possession"), survey.possession_summary],
              [t("detail.lease"), survey.lease_text],
              ...survey.objects.map((one): [string, string] => [
                t("detail.objectNumber", { n: one.object_seq }),
                joined(
                  one.possession_text,
                  !!one.lease_count && t("detail.leaseCount", { n: one.lease_count }),
                ),
              ]),
            ]}
          />
          <SourceTable
            label={t("detail.lease")}
            heads={[
              t("detail.tenant"),
              t("detail.tenantPart"),
              t("detail.tenantUsage"),
              t("detail.tenantDeposit"),
              t("detail.tenantRent"),
              t("detail.tenantMoveIn"),
              t("detail.tenantFixed"),
            ]}
            rows={(survey.tenants ?? []).map((tenant) => [
              tenant.name,
              tenant.leased_part_raw,
              tenant.usage_raw,
              tenant.deposit_raw,
              tenant.monthly_rent_raw,
              tenant.move_in_raw,
              tenant.fixed_date_raw,
            ])}
          />
        </Group>
      )}
    </Stack>
  );
}

function Items({
  t,
  here,
  round,
  detail,
}: {
  t: Translate;
  /** The addresses of the 목록 on this parcel. */
  here: string[];
  round: CourtAuctionRound;
  detail: Detail;
}) {
  const appraisal = detail.appraisal;
  const points = (detail.appraisal_points ?? []).filter(({ content }) => content);
  const annexes = detail.annexes ?? [];
  return (
    <Stack gap="24">
      <Written
        rows={[
          [t("address"), here.join("\n")],
          [t("buildingName"), round.building_name],
          [t("court"), [round.court_name, round.department_name].filter(Boolean).join(" ")],
          [t("detail.itemRemarks"), detail.spec?.item_remarks],
        ]}
      />
      {!!detail.objects?.length && (
        <Group title={t("detail.objects")}>
          <Written
            rows={detail.objects.map((one) => [
              t("detail.objectNumber", { n: one.object_seq }),
              [
                joined(
                  one.list_kind_name,
                  one.realty_kind,
                  one.land_category,
                  one.area_raw,
                  money(one.appraisal_amount_krw),
                ),
                one.building_structure,
                one.closure_kind_name && `${t("detail.closure")} ${one.closure_kind_name}`,
              ]
                .filter(Boolean)
                .join("\n"),
            ])}
          />
        </Group>
      )}
      {annexes.length > 0 && (
        <Group title={t("detail.annexes")}>
          <Records
            of={annexes.map(({ object_seq, usage_raw, structure_raw, area_raw }) => ({
              title: usage_raw ?? t("detail.annexes"),
              notes: [t("detail.objectNumber", { n: object_seq }), structure_raw, area_raw],
            }))}
          />
        </Group>
      )}
      {appraisal && (
        <Group title={t("detail.appraisal")}>
          <Written
            rows={[
              [t("detail.priceBasis"), dayOf(appraisal.price_basis_date)],
              [t("detail.written"), dayOf(appraisal.written_date)],
              [t("detail.appraiser"), appraisal.appraiser_name],
              [t("detail.opinion"), appraisal.opinion],
            ]}
          />
        </Group>
      )}
      {points.map(({ item_name, content }, at) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: the site's list order is the row's identity.
        <Group key={at} title={item_name ?? t("detail.appraisalPoints")}>
          <Text as="p" typography="caption" color="secondary" lines>
            {content}
          </Text>
        </Group>
      ))}
    </Stack>
  );
}

/** The case's own record, each list folded with its count. */
function record(t: Translate, detail: Detail): SaleDetails["record"] {
  const filings = detail.filings ?? [];
  const deliveries = detail.deliveries ?? [];
  const related = detail.related_cases ?? [];
  const parties = detail.parties ?? [];
  const lists = [
    {
      id: "filings",
      count: filings.length,
      children: (
        <Dated
          of={filings.map((one) => ({
            day: one.received_date ?? UNSAID,
            value: [one.filer_role, one.document_kind, one.action].filter(Boolean).join(" "),
            notes: [one.result],
          }))}
        />
      ),
    },
    {
      id: "deliveries",
      count: deliveries.length,
      children: (
        <Dated
          of={deliveries.map((one) => ({
            day: one.registered_date ?? UNSAID,
            value: [one.recipient_role, one.document_kind, one.action].filter(Boolean).join(" "),
            notes: [dayOf(one.reached_date), one.delivery_result],
          }))}
        />
      ),
    },
    {
      id: "relatedCases",
      count: related.length,
      children: (
        <Records
          of={related.map((one) => ({
            title: one.related_user_case_no ?? UNSAID,
            notes: [one.relation_kind_name],
          }))}
        />
      ),
    },
    {
      id: "parties",
      count: parties.reduce((all, { count }) => all + count, 0),
      children: (
        <Written
          rows={parties.map(({ kind_name, count, names }) => {
            const others = count - (names?.length ?? 0);
            return [
              kind_name ?? UNSAID,
              names?.length
                ? joined(...names, others > 0 && t("detail.others", { count: others }))
                : count,
            ];
          })}
        />
      ),
    },
  ] as const;
  return lists.flatMap(({ id, count, children }) =>
    count > 0
      ? [{ id, title: t(`detail.${id}`), summary: t("detail.count", { count }), children }]
      : [],
  );
}
