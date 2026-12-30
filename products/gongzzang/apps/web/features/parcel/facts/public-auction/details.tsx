/** @jsxImportSource @perfectory/ui */
import { formatAreaM2, formatPrice } from "@perfectory/korean";
import { Stack, Text } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { wordOf } from "@/lib/i18n/word-of";
import { onbidMediaSrc } from "@/lib/media/parcel-media";
import { Group, Quiet, UNSAID } from "../../fact";
import { dayLabel } from "../../provider-values";
import { type SaleDetails, SourceTable, Written } from "../../sale-parts";
import { useWaitWords } from "../../sale-words";
import { type OnbidSale, waitOf } from "../../sales";
import type text from "./ko.json";
import type {
  PublicAuctionAnnouncement,
  PublicAuctionItem,
  PublicAuctionRound,
} from "./public-auction";

// What a buyer reads about an item beyond its price: its detail, the 공매재산명세서 and rights, the bid conditions and
// every round's schedule, earlier rounds' results, appraisals, maps and the announcement. Every label is the provider's
// own item name (data.go.kr 활용가이드 항목명, `parcel.publicAuction.fields`), every coded value the name the provider
// sent with it (`*_nm`); a field the provider left empty is not shown.

type Translate = ReturnType<typeof useTranslations<"parcel.publicAuction">>;
type Values = Record<string, unknown>;

const DATE_KEY = /(_ymd|_dt|_dudt)$/;
const MONEY_KEY = /(_amt|_espc|_tdps|_cmsn|_prc|_krw|_indct_cont)$/;
const PERCENT_KEY = /(_rto|_rate|_crrt|_cfct)$/;

/** A provider value for the screen: `yyyyMMdd[HHmm]` as a date, a sum of won as won, the rest as given. */
function shown(key: string, value: unknown): string | null {
  if (value == null || value === "") return null;
  const text = String(value).trim();
  if (text === "") return null;
  if (DATE_KEY.test(key) && /^\d{8}(\d{4}(\d{2})?)?$/.test(text)) {
    const day = dayLabel(text.slice(0, 8));
    return text.length >= 12 ? `${day} ${text.slice(8, 10)}:${text.slice(10, 12)}` : day;
  }
  if (MONEY_KEY.test(key) && /^-?\d+(\.\d+)?$/.test(text)) return formatPrice(Number(text));
  if (PERCENT_KEY.test(key) && /^-?\d+(\.\d+)?$/.test(text)) return `${text}%`;
  return text;
}

type Sections = (typeof text)["fields"];
type Section = keyof Sections;
/** The sections that are lists, each with a name of its own. */
type Table = Section & keyof (typeof text)["tables"];
type KeyOf<Of extends Section> = keyof Sections[Of] & string;
/** The provider's own name of a value; its section and key are checked where they are listed. */
const fieldName = <Of extends Section>(t: Translate, section: Of, key: KeyOf<Of>) =>
  t(`fields.${section}.${key}` as Parameters<Translate>[0]);

const tableName = (t: Translate, section: Table) => t(`tables.${section}`);

/** The provider's values under its own names. Null when it filled none of them. */
function Fields<Of extends Section>({
  t,
  section,
  values,
  keys,
}: {
  t: Translate;
  section: Of;
  values: Values | null | undefined;
  keys: readonly KeyOf<Of>[];
}) {
  return (
    <Written rows={keys.map((key) => [fieldName(t, section, key), shown(key, values?.[key])])} />
  );
}

type Listed<Of extends Section> = {
  t: Translate;
  section: Of;
  rows: readonly Values[] | null | undefined;
  keys: readonly KeyOf<Of>[];
};

/** A provider list as a table of the keys any of its rows fills, in the order given. */
function ListTable<Of extends Table>({ t, section, rows, keys }: Listed<Of>) {
  return (
    <SourceTable
      label={tableName(t, section)}
      heads={keys.map((key) => fieldName(t, section, key))}
      rows={(rows ?? []).map((row) => keys.map((key) => shown(key, row[key])))}
    />
  );
}

const DETAIL = [
  "zadr_nm",
  "cltr_radr",
  "loc_vnty_pscd_cont",
  "utlz_pscd_cont",
  "icdl_cdtn_cont",
  "pytn_mtrs_cont",
  "dspl_vld_cont",
  "purr_qlfc_cont",
  "cltr_etc_cont",
  "frst_pbanc_ymd",
] as const;
const AREAS = ["cland_cont", "sqms_cont", "purs_alc_cont", "dtl_cltr_nm"] as const;
const STATEMENT = [
  "dlgt_org_nm",
  "mng_no",
  "pbanc_ymd",
  "dtbt_rqr_edtm_ymd",
  "pbct_tdps",
  "zadr",
  "alc_cont",
  "pbct_espc",
  "bid_perd",
  "opbd_ymd",
  "dodisp_dudt",
  "ersr_excl_rgt_cont",
  "stty_ebr_vld_cont",
  "pytn_mtrs_cont",
  "prcv_ymd",
  "etc_smry_cont",
  "szr_prpt_indct_cont",
] as const;
const LEASES = [
  "irst_div_nm",
  "cltr_inpr_nm",
  "bid_grtee_amt",
  "mthr_amt",
  "conv_grtee_amt",
  "cfmtn_ymd",
  "mvin_ymd",
] as const;
const OCCUPANCY = [
  "ocpy_rel_cd_nm",
  "acpm_prpt_ocpy_irps_flnm",
  "ctrt_ymd",
  "mvin_ymd",
  "cfmtn_ymd",
  "acpm_grtee_amt",
  "rnt_amt",
  "lsd_part_cont",
] as const;
const REGISTRY = ["irst_div_nm", "cltr_inpr_nm", "rgst_ymd", "inpr_stng_amt"] as const;
const DISTRIBUTION = [
  "rgt_rel_cd_nm",
  "acpm_prpt_bond_dcl_flnm",
  "stng_ymd",
  "bond_dclr_stng_amt",
  "dtbt_rqr_yn",
  "dtbt_rqr_ymd",
  "dtbt_rqr_amt",
  "ersr_psbl_yn",
  "etc_cont",
] as const;
const BATCH = [
  "cltr_mng_no",
  "onbid_cltr_nm",
  "prpt_div_nm",
  "dsps_mthod_nm",
  "cltr_usg_scls_ctgr_nm",
  "usbd_nft",
  "apsl_evl_amt",
  "land_sqms",
  "bld_sqms",
] as const;
const CORRECTIONS = ["crtn_ymd", "crtn_item_cont", "bfmdf_lst_cont", "afmdf_lst_cont"] as const;
const BID_INFO = [
  "pbct_tdps_cont",
  "pcmt_pay_mtd_cont",
  "pcmt_pay_term_cont",
  "bid_vld_crtr_cont",
  "qlfc_lmt_cdtn_cont",
  "rgn_lmt_cdtn_cont",
  "etc_lmt_cdtn_cont",
  "ptct_cmsn",
  "bid_rltn_dcmt_cont",
  "bid_rltn_dcmt_sbmsn_term_nm",
  "bid_rltn_dcmt_sbmsn_mthod_nm",
  "nrnk_aply_psbl_yn",
  "tdps_sbtn_dcmt_yn",
  "tdps_sbtn_dcmt_cont",
  "tdps_sbtn_dcmt_sbmsn_term_nm",
  "tdps_sbtn_dcmt_sbmsn_mthod_nm",
  "bid_ptct_aply_yn",
  "bid_ptct_aply_dcmt_cont",
  "bid_ptct_aply_term_nm",
  "bid_ptct_dcmt_sbmsn_mthod_nm",
  "collb_mthod_dcmt_cont",
  "collb_dcmt_sbmsn_mthod_nm",
  "collb_dcmt_sbmsn_term_nm",
  "subt_bid_dcmt_cont",
  "subt_bid_dcmt_sbmsn_mthod_nm",
  "subt_bid_dcmt_sbmsn_term_nm",
  "smns_ip_dpcn_bid_blckt_yn",
  "opsn_cltr_bid_psbl_yn",
  "bid_psbl_cltr_qnty",
  "prcn_nsq_bid_rslt_nm",
  "prcn_nsq_lowst_bid_prc",
  "pytn_mtrs_cont",
] as const;
// The evaluation and reasonable-highest-price terms, when the round is sold by them.
const EVALUATION = [
  "evl_ptdb_clg_cont",
  "evl_perd_cont",
  "bid_prc_asmc_calcw_cont",
  "crtr_amt_bid_nm",
  "min_esure_amt",
  "min_esure_rate",
  "crtr_amt",
  "crtr_rate",
  "rsv_prc_rng_cont",
  "rsv_prc_chc_num",
  "rsv_prc_etmt_num",
  "tplm_crrt",
  "rsnb_hghprc_cfct",
] as const;
const EVALUATION_ITEMS = [
  "evl_item_cont",
  "evl_item_ptdb_scr",
  "evl_item_desc_cont",
  "evl_item_rmk_cont",
] as const;
const SCHEDULE = [
  "pbct_nsq",
  "bid_div_nm",
  "cltr_bid_bgng_dt",
  "cltr_bid_end_dt",
  "cltr_opbd_dt",
  "pbct_opbd_plc_cont",
  "lowst_bid_prc_indct_cont",
  "cltr_dodisp_dt",
] as const;
const EARLIER = [
  "pbct_nsq",
  "cltr_opbd_dt",
  "pbct_stat_nm",
  "lowst_bid_prc_indct_cont",
  "scfb_amt",
  "apsl_prc_ctrs_lowst_bid_rto",
  "frst_ctrs_lowst_bid_prc_rto",
] as const;
const HISTORY = [
  "pbct_nsq",
  "pbct_stat_nm",
  "opened_at",
  "lowest_bid_price_krw",
  "winning_bid_amount_krw",
  "valid_bidder_count",
  "invalid_bidder_count",
  "apsl_prc_ctrs_scfb_prc_rto",
  "lowst_bid_ctrs_scfb_prc_rto",
  "rtrcn_rsn_cont",
  "afsb_rtrcn_rsn_cont",
] as const;
const APPRAISALS = ["apsl_evl_org_nm", "apsl_appr_nm", "apsl_evl_ymd", "apsl_evl_amt"] as const;
const ANNOUNCEMENT = [
  "onbid_pbanc_nm",
  "pbanc_mng_no",
  "pbanc_kind_nm",
  "org_nm",
  "rspb_sbr_nm",
  "pbanc_ymd",
  "cltr_opbd_dt",
  "exct_stat_nm",
  "pbanc_org_nm",
  "pbanc_nsq_nm",
  "bid_amt_rls_yn",
  "pbanc_ptct_qlfc_cont",
  "ptct_cmsn",
  "pbanc_rtrcn_rsn_cont",
  "rltn_pbanc_mng_no",
  "rltn_pbanc_nm",
] as const;
// The item's media beyond its photos: the maps.
const IMAGE_FORMATS = new Set(["jpg", "png", "gif"]);

// The round's values a buyer reads beside the money and the window, in the provider's words.
const ROUND_ROWS = [
  "prpt_div_nm",
  "dsps_mthod_nm",
  "cptn_mthod_nm",
  "bid_mthod_nm",
  "bid_div_nm",
  "pbct_stat_nm",
  "usbd_nft",
  "first_bid_price_krw",
  "org_name",
  "rqst_org_nm",
  "dtbt_rqr_edtm_cont",
  "evc_rsby_trgt_cont",
  "rent_mthod_nm",
  "rent_perd_cont",
  "totalamt_unpc_div_nm",
  "bid_prgn_nft",
  "cltr_mng_no",
] as const;
// The provider's Y/N conditions shown as a tag when they hold.
const FLAGS = [
  "pvct_trgt_yn",
  "batc_bid_yn",
  "crtn_yn",
  "eltr_grpr_use_yn",
  "collb_bid_psbl_yn",
  "subt_bid_psbl_yn",
  "twtm_gthr_bid_psbl_yn",
] as const;

type Paper = { sha256?: string | null; media_format?: string | null };

const some = (list: readonly unknown[] | null | undefined): boolean => (list ?? []).length > 0;

/** One item of Onbid's, in the provider's words. */
export function useOnbidDetails(sale: OnbidSale): SaleDetails {
  const t = useTranslations("parcel.publicAuction");
  const { at: round, day, wait } = sale;
  const { item, announcement } = round;
  const appraisals = item?.detail?.apsl_evl_clg_list ?? [];
  const area = (m2: number | null | undefined) => (m2 ? formatAreaM2(m2) : UNSAID);
  const number = announcement?.pbanc_mng_no ?? round.onbid_pbanc_no;
  // A paper without its file is one we do not open: its name, and where the whole of it is.
  const paperOf = (
    name: string,
    { sha256, media_format }: Paper,
    seeAt: string,
    opened?: string,
  ): SaleDetails["papers"][number] =>
    sha256
      ? { name, href: onbidMediaSrc({ sha256, media_format: media_format ?? "pdf" }), note: opened }
      : { name, note: seeAt };
  const appraisalBy = (firm: string | null | undefined, paper: Paper) =>
    paperOf(
      [t("appraisalDocument"), firm].filter(Boolean).join(" · "),
      paper,
      t("seeOnbid"),
      t("somePages"),
    );
  const documents = round.photos.filter(({ media_kind }) => media_kind === "appraisal");
  const listed = [...documents, ...appraisals].map(({ sha256 }) => sha256);
  const attached = (announcement?.atch_file_list ?? [])
    // A file listed before is left out before the rest are numbered: no number is skipped.
    .filter(
      ({ sha256 }, order, all) =>
        !sha256 ||
        (!listed.includes(sha256) && all.findIndex((one) => one.sha256 === sha256) === order),
    )
    .map((paper) => ({
      word: wordOf(t, `paperKind.${paper.paper_kind}`) ?? t("attachment"),
      paper,
    }));
  const usage = round.usg_scls_ctgr_name ?? round.usg_mcls_ctgr_name ?? round.usg_lcls_ctgr_name;
  return {
    address: item?.detail?.zadr_nm ?? null,
    photos: photosOf(t, round),
    marks: [
      usage,
      round.share_item_yn === "Y" && t("share"),
      ...FLAGS.map((flag) => round[flag] === "Y" && t(`fields.round.${flag}`)),
    ].filter((mark) => typeof mark === "string"),
    glance: [
      [t(wait?.until === "begins" ? "begins" : "ends"), dayLabel(day)],
      [t("land"), area(round.land_area_m2)],
      [t("building"), area(round.building_area_m2)],
    ],
    days: <Days t={t} sale={sale} />,
    rights: rights(t, item),
    items: <Items t={t} item={item} usage={usage} />,
    record: record(t, item, announcement),
    papers: [
      // The provider titles an appraisal with its firm.
      ...documents.map((paper) => appraisalBy(paper.title, paper)),
      ...appraisals
        // Many appraisals come as an amount and a firm alone: Onbid has no file of them either.
        .filter(({ media_format }) => media_format)
        .map((paper) => appraisalBy(paper.apsl_evl_org_nm, paper)),
      ...attached.map(({ word, paper }, order): SaleDetails["papers"][number] => {
        const nth = attached.slice(0, order + 1).filter((one) => one.word === word).length;
        return paperOf(
          `${word} ${nth}`,
          paper,
          [t("seeAnnouncement"), number].filter(Boolean).join(" · "),
          paper.paper_kind === "appraisal" ? t("somePages") : undefined,
        );
      }),
    ].filter(
      (paper, order, all) =>
        all.findIndex((one) => (one.href ?? one.name) === (paper.href ?? paper.name)) === order,
    ),
  };
}

/** The item's photos in Onbid's order, then its maps. */
function photosOf(t: Translate, { photos, item }: PublicAuctionRound): SaleDetails["photos"] {
  return [
    ...photos
      .filter(({ media_kind }) => media_kind === "photo")
      // The display sizes are made from the original when it has landed, else from the provider's thumbnail.
      .map((photo) => ({ ...(photo.original ?? photo), title: photo.title })),
    ...(item?.media ?? []).flatMap(({ sha256, media_format, media_kind }) =>
      sha256 && media_format && IMAGE_FORMATS.has(media_format)
        ? [{ sha256, media_format, title: wordOf(t, `mediaKind.${media_kind}`) }]
        : [],
    ),
  ];
}

function Days({ t, sale: { rounds, at: round } }: { t: Translate; sale: OnbidSale }) {
  const waits = useWaitWords();
  const bid = round.item?.bid_info;
  const percent = (value: number | null | undefined) => (value == null ? null : `${value}%`);
  return (
    <Stack gap="24">
      <SourceTable
        label={t("tables.rounds")}
        heads={[t("heads.round"), t("lowestBid"), t("bidPeriod"), t("heads.wait")]}
        // 새 회차가 먼저예요. 스무 줄만 보일 때 지금 회차가 뒤에 숨지 않아요.
        rows={rounds
          .toReversed()
          .map((one) => [
            one.pbct_nsq == null ? UNSAID : t("round", { sequence: Number(one.pbct_nsq) }),
            one.lowest_bid_price_krw != null && formatPrice(one.lowest_bid_price_krw),
            [one.bid_begins_at, one.bid_ends_at]
              .flatMap((day) => (day ? [kst(day)] : []))
              .join(" ~ "),
            waits(waitOf(one).wait),
          ])}
      />
      <Written
        rows={[
          ...ROUND_ROWS.map((key): [string, string | null] => [
            t(`fields.round.${key}`),
            shown(key, round[key]),
          ]),
          [
            t("fields.round.apsl_prc_ctrs_lowst_bid_rto"),
            percent(round.apsl_prc_ctrs_lowst_bid_rto),
          ],
          [
            t("fields.round.frst_ctrs_lowst_bid_prc_rto"),
            percent(round.frst_ctrs_lowst_bid_prc_rto),
          ],
          [t("fields.round.fee_rate"), percent(round.fee_rate)],
        ]}
      />
      {bid && (
        <Group title={t("sections.bidInfo")}>
          <Fields t={t} section="bidInfo" values={bid} keys={BID_INFO} />
          <ListTable t={t} section="cseq" rows={bid.cseq_bid_inf_clg_list} keys={SCHEDULE} />
          <Fields t={t} section="bidInfo" values={bid} keys={EVALUATION} />
          <ListTable
            t={t}
            section="evl"
            rows={bid.prpsl_evl_item_clg_list}
            keys={EVALUATION_ITEMS}
          />
        </Group>
      )}
    </Stack>
  );
}

/** The 공매재산명세서 and what the provider lists of its rights. Null when it holds none. */
function rights(t: Translate, item: PublicAuctionItem | undefined) {
  const detail = item?.detail;
  if (!detail) return null;
  const { paps_inf, leas_inf_list, ocpy_rel_list, rgst_prmr_inf_list, dtbt_rqr_mtrs_list } = detail;
  const lists = [paps_inf, leas_inf_list, ocpy_rel_list, rgst_prmr_inf_list, dtbt_rqr_mtrs_list];
  if (!lists.some(some)) return null;
  return (
    <Stack gap="24">
      {(paps_inf ?? []).map((statement, at) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: the provider's 0..1 statement has no id.
        <Fields key={at} t={t} section="paps" values={statement} keys={STATEMENT} />
      ))}
      <Titled t={t} section="leas" rows={leas_inf_list} keys={LEASES} />
      <Titled t={t} section="ocpy" rows={ocpy_rel_list} keys={OCCUPANCY} />
      <Titled t={t} section="rgst" rows={rgst_prmr_inf_list} keys={REGISTRY} />
      <Titled t={t} section="dtbt" rows={dtbt_rqr_mtrs_list} keys={DISTRIBUTION} />
    </Stack>
  );
}

/** A provider list under its name, when it has any. */
function Titled<Of extends Table>(list: Listed<Of>) {
  if (!some(list.rows)) return null;
  return (
    <Group title={tableName(list.t, list.section)}>
      <ListTable {...list} />
    </Group>
  );
}

function Items({
  t,
  item,
  usage,
}: {
  t: Translate;
  item: PublicAuctionItem | undefined;
  usage: string | null | undefined;
}) {
  const detail = item?.detail;
  if (!detail) return <Written rows={[[t("usage"), usage]]} />;
  return (
    <Stack gap="24">
      <Written rows={[[t("usage"), usage]]} />
      <Fields t={t} section="detail" values={detail} keys={DETAIL} />
      <Titled t={t} section="sqms" rows={detail.sqms_list} keys={AREAS} />
      <Titled t={t} section="batc" rows={detail.batc_bid_cltr_clg_list} keys={BATCH} />
      <Titled t={t} section="apsl" rows={detail.apsl_evl_clg_list} keys={APPRAISALS} />
    </Stack>
  );
}

function record(
  t: Translate,
  item: PublicAuctionItem | undefined,
  announcement: PublicAuctionAnnouncement | undefined,
): SaleDetails["record"] {
  const opened = item?.history ?? [];
  const earlier = item?.bid_info?.prcn_bid_clg_list ?? [];
  const corrections = item?.detail?.crtn_lst_clg_list ?? [];
  const results = opened.length || earlier.length;
  const folded: SaleDetails["record"] = [];
  if (results > 0) {
    folded.push({
      id: "history",
      title: t("sections.history"),
      summary: t("count", { count: results }),
      children: opened.length ? (
        <ListTable t={t} section="history" rows={opened} keys={HISTORY} />
      ) : (
        <ListTable t={t} section="prcn" rows={earlier} keys={EARLIER} />
      ),
    });
  }
  if (corrections.length > 0) {
    folded.push({
      id: "corrections",
      title: t("sections.corrections"),
      summary: t("count", { count: corrections.length }),
      children: <ListTable t={t} section="crtn" rows={corrections} keys={CORRECTIONS} />,
    });
  }
  if (announcement) {
    folded.push({
      id: "announcement",
      title: t("sections.announcement"),
      summary: announcement.org_nm ?? announcement.onbid_pbanc_nm ?? UNSAID,
      children: (
        <Stack gap="16">
          <Fields t={t} section="announcement" values={announcement} keys={ANNOUNCEMENT} />
          {announcement.anncm_al_cont && (
            <Group title={t("fields.announcement.anncm_al_cont")}>
              <Text as="p" typography="caption" color="secondary" lines>
                {announcement.anncm_al_cont}
              </Text>
            </Group>
          )}
          {announcement.anncm_al_cont_omitted && <Quiet>{t("announcementTextOmitted")}</Quiet>}
        </Stack>
      ),
    });
  }
  return folded;
}

// 입찰 일시는 UTC(Z)로 발행되므로 한국 시간으로 보여준다.
const kstFormat = new Intl.DateTimeFormat("ko-KR", {
  timeZone: "Asia/Seoul",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
});
function kst(iso: string): string {
  return kstFormat.format(new Date(iso));
}
