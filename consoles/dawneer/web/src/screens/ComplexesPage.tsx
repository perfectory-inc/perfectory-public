/** @jsxImportSource @perfectory/ui */
import { formatArea, formatDay, formatTime } from "@perfectory/korean";
import { Card, InfoList, Result, SearchField, Select, Stack, Text, TextButton } from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import { useState } from "react";

import { COMPLEX_KIND_LABEL, DEVELOPMENT_STAGE_LABEL, LOT_SALES_LABEL, label, sourceWord } from "../lib/catalogLabels";
import { readNow } from "../lib/asks";
import { refusal } from "../lib/refusal";
import { type ComplexFilter, complexesFound, complexesOptions, complexProfileOptions, sidosOf } from "../lib/complexes";
import { ListAndOne, One } from "../parts/ListAndOne";
import { Screen } from "../parts/Screen";
import { Held, Shown } from "../parts/Shown";

const STAGES = Object.entries(DEVELOPMENT_STAGE_LABEL).map(([value, label]) => ({ value, label }));

const LOST = { title: "산업단지를 불러오지 못했습니다", why: (error: Error) => refusal(error) };
const areaText = (area: string | null | undefined) => area && formatArea(Number(area));
const day = (date: string | null | undefined) => date && formatDay(date);

/** The industrial complexes, searchable, with the one opened beside them. */
export function ComplexesPage({ complexId }: { complexId: string | null }) {
  return (
    <ListAndOne
      list={<ComplexList openedId={complexId} />}
      one={complexId && <ComplexView key={complexId} complexId={complexId} />}
    />
  );
}

function ComplexList({ openedId }: { openedId: string | null }) {
  const [filter, setFilter] = useState<ComplexFilter>({});
  const read = useRead(complexesOptions());
  const show = (change: ComplexFilter) => setFilter({ ...filter, ...change });

  return (
    <Screen title="산업단지">
      <Card gap="16">
        <Stack row wrap gap="8">
          <SearchField label="이름이나 단지 번호" value={filter.q ?? ""} onSearch={(q) => show({ q })} />
          <Select label="시도" none="모두" value={filter.sidoCode} options={sidosOf(readNow(read) ?? [])} onChange={(sidoCode) => show({ sidoCode })} />
          <Select
            label="조성 단계"
            none="모두"
            value={filter.developmentStage}
            options={STAGES}
            onChange={(developmentStage) => show({ developmentStage })}
          />
          <Select
            label="정렬"
            none="이름"
            value={filter.sort}
            options={[
              { value: "area", label: "면적이 큰 것부터" },
              { value: "code", label: "단지 번호" },
            ]}
            onChange={(sort) => show({ sort })}
          />
        </Stack>
        <Shown read={read} waiting="산업단지를 불러오는 중" lost={LOST}>
          {(all) => (
            <Held
              rows={complexesFound(all, filter)}
              none="그런 산업단지가 없습니다"
              label="산업단지"
              rowKey={(one) => one.complex_id}
              current={(one) => one.complex_id === openedId}
              columns={[
                {
                  title: "이름",
                  rowHeader: true,
                  wide: true,
                  cell: (one) => <TextButton href={`/complexes/${one.complex_id}`}>{one.name}</TextButton>,
                },
                { title: "단지 번호", nowrap: true, cell: (one) => one.official_complex_code },
                { title: "유형", nowrap: true, cell: (one) => label(COMPLEX_KIND_LABEL, one.kind) },
                { title: "시도", nowrap: true, cell: (one) => one.sido_name },
                { title: "조성 단계", nowrap: true, cell: (one) => label(DEVELOPMENT_STAGE_LABEL, one.development_stage) },
                { title: "면적", align: "end", nowrap: true, cell: (one) => areaText(one.official_area_sqm) },
              ]}
            />
          )}
        </Shown>
      </Card>
    </Screen>
  );
}

/** One complex, with everything its source says of it. */
function ComplexView({ complexId }: { complexId: string }) {
  const read = useRead(complexesOptions());
  const listed = readNow(read)?.find((one) => one.complex_id === complexId);
  const profile = useRead(listed ? complexProfileOptions(listed.profile_object_key) : null);
  return (
    <One title={listed?.name} href="/complexes">
      <Shown read={read.flatMap(() => profile)} waiting="산업단지를 불러오는 중" lost={LOST}>
        {(one) =>
          one ? (
            <>
              <Text typography="body-small" color="tertiary">
                {formatTime(one.published_at_utc)}에 바뀜
              </Text>
              <Card>
                <InfoList
                  rows={[
                    ["단지 번호", one.official_complex_code],
                    ["유형", sourceWord(one.kind_raw, COMPLEX_KIND_LABEL, one.kind)],
                    ["주소", one.address_text],
                    ["면적", areaText(one.official_area_sqm)],
                    ["조성 단계", sourceWord(one.status_raw, DEVELOPMENT_STAGE_LABEL, one.development_stage)],
                    ["조성 진행률", one.development_progress_percent && `${one.development_progress_percent}%`],
                    ["분양", sourceWord(one.lot_sales_status_raw, LOT_SALES_LABEL, one.lot_sales_status)],
                    ["유치업종", one.invited_industries_raw && <Lines key="industries">{one.invited_industries_raw}</Lines>],
                    ["관리기관", one.management_agency_name],
                    ["시행자", one.developer_name],
                    ["지정일", day(one.designated_date)],
                    ["착공일", day(one.construction_start_date)],
                    ["준공일", day(one.completion_date)],
                    ["사업기간", one.business_period_raw],
                    ["근거법", one.designation_basis_law_raw],
                    ["개발방식", one.development_method_raw],
                    ["개발목적", one.development_purpose_raw && <Lines key="purpose">{one.development_purpose_raw}</Lines>],
                  ]}
                />
              </Card>
            </>
          ) : (
            <Result title="없는 산업단지입니다" />
          )
        }
      </Shown>
    </One>
  );
}

/** Text as its source broke it into lines. */
function Lines({ children }: { children: string }) {
  return <Text lines>{children}</Text>;
}
