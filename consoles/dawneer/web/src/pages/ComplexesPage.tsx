/** @jsxImportSource @perfectory/ui */
import { formatArea, formatDay, formatNumber, formatTime } from "@perfectory/korean";
import { Badge, Card, InfoList, Result, SearchField, Select, Skeleton, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useRef, useState } from "react";

import { ApiError, type ComplexFilter, type DawneerClient } from "../api/client";
import { COMPLEX_KIND_LABEL, DEVELOPMENT_STAGE_LABEL, LOT_SALES_LABEL, sourceWord } from "../lib/catalogLabels";
import { Failed } from "../parts/Failed";
import { PageButtons } from "../parts/PageButtons";

const PAGE_SIZE = 50;
const STAGES = Object.entries(DEVELOPMENT_STAGE_LABEL).map(([value, label]) => ({ value, label }));

const refusal = (error: Error) =>
  error instanceof ApiError && error.status === 404 ? "없는 산업단지입니다." : "서버가 답하지 않았습니다. 잠시 뒤 다시 하세요.";
const day = (date: string | null | undefined) => date && formatDay(date);

/** The industrial complexes, searchable, or the one opened. */
export function ComplexesPage({ client, complexId }: { client: DawneerClient; complexId: string | null }) {
  // Kept while a complex is open, so its way back leads to the same page of the list.
  const [filter, setFilter] = useState<ComplexFilter>({ sort: "name_asc", page: 0, size: PAGE_SIZE });
  if (complexId) return <ComplexView key={complexId} client={client} complexId={complexId} />;
  return <ComplexList client={client} filter={filter} onFilter={setFilter} />;
}

function ComplexList({
  client,
  filter,
  onFilter,
}: {
  client: DawneerClient;
  filter: ComplexFilter;
  onFilter: (filter: ComplexFilter) => void;
}) {
  const list = useQuery({ queryKey: ["complexes", filter], queryFn: () => client.listComplexes(filter) });
  // The 시도 names come with the list and do not depend on the filter: the last ones stay while the next page loads.
  const sidos = useRef<{ value: string; label: string }[]>([]);
  if (list.data) sidos.current = list.data.sido_facet.map((one) => ({ value: one.sido_code, label: one.sido_name ?? one.sido_code }));
  const show = (change: ComplexFilter) => onFilter({ ...filter, page: 0, ...change });
  const page = filter.page ?? 0;

  return (
    <Stack as="section" gap="16">
      <Text as="h1" typography="title">
        산업단지
      </Text>
      <Card gap="16">
        <Stack row wrap gap="8">
          <SearchField label="이름이나 단지 번호" value={filter.q ?? ""} onSearch={(q) => show({ q })} />
          <Select label="시도" none="모두" value={filter.sidoCode} options={sidos.current} onChange={(sidoCode) => show({ sidoCode })} />
          <Select
            label="조성 단계"
            none="모두"
            value={filter.developmentStage}
            options={STAGES}
            onChange={(developmentStage) => show({ developmentStage })}
          />
          <Select
            label="차례"
            none="이름"
            value={filter.sort === "name_asc" ? undefined : filter.sort}
            options={[
              { value: "area_desc", label: "면적이 큰 것부터" },
              { value: "official_complex_code_asc", label: "단지 번호" },
            ]}
            onChange={(sort) => show({ sort: sort ?? "name_asc" })}
          />
        </Stack>
        {list.isError ? (
          <Failed title="산업단지를 불러오지 못했습니다" why={refusal(list.error)} query={list} />
        ) : list.data?.complexes.length === 0 ? (
          <Result title="그런 산업단지가 없습니다" />
        ) : (
          <Table
            label="산업단지"
            rows={list.data?.complexes}
            rowKey={(one) => one.id}
            columns={[
              {
                title: "이름",
                rowHeader: true,
                wide: true,
                cell: (one) => <TextButton href={`#/complexes/${one.id}`}>{one.name}</TextButton>,
              },
              { title: "단지 번호", nowrap: true, cell: (one) => one.official_complex_code },
              { title: "유형", nowrap: true, cell: (one) => sourceWord(one.kind_raw, COMPLEX_KIND_LABEL, one.kind) },
              {
                title: "시도",
                nowrap: true,
                cell: (one) => sidos.current.find((sido) => sido.value === one.sido_code)?.label,
              },
              {
                title: "조성 단계",
                nowrap: true,
                cell: (one) => sourceWord(one.status_raw, DEVELOPMENT_STAGE_LABEL, one.development_stage),
              },
              { title: "면적", align: "end", nowrap: true, cell: (one) => formatArea(one.area_m2) },
            ]}
          />
        )}
        {list.data && list.data.complexes.length > 0 && (
          <Text typography="caption" color="tertiary">
            모두 {formatNumber(list.data.total)}개 가운데 {formatNumber(page * PAGE_SIZE + 1)}–
            {formatNumber(page * PAGE_SIZE + list.data.complexes.length)}
          </Text>
        )}
        <PageButtons previous={page > 0 && (() => show({ page: page - 1 }))} next={list.data?.has_next && (() => show({ page: page + 1 }))} />
      </Card>
    </Stack>
  );
}

/** One complex, with everything its source says of it. */
function ComplexView({ client, complexId }: { client: DawneerClient; complexId: string }) {
  const complex = useQuery({ queryKey: ["complex", complexId], queryFn: () => client.getComplex(complexId) });
  const one = complex.data;
  return (
    <Stack as="section" gap="16">
      <Text typography="body-small">
        <TextButton href="#/complexes" back color="neutral">
          산업단지
        </TextButton>
      </Text>
      {complex.isError ? (
        <Failed title="산업단지를 불러오지 못했습니다" why={refusal(complex.error)} query={complex} />
      ) : !one ? (
        <div aria-busy="true" aria-label="산업단지를 불러오는 중">
          <Skeleton size="block" />
        </div>
      ) : (
        <>
          <Stack row wrap gap="8">
            <Text as="h1" typography="title">
              {one.name}
            </Text>
            <Badge>{sourceWord(one.kind_raw, COMPLEX_KIND_LABEL, one.kind)}</Badge>
            <Text typography="body-small" color="tertiary">
              {formatTime(one.updated_at)}에 바뀜
            </Text>
          </Stack>
          <Card>
            <InfoList
              rows={[
                ["단지 번호", one.official_complex_code],
                ["주소", one.address_text],
                ["면적", formatArea(one.area_m2)],
                ["조성 단계", sourceWord(one.status_raw, DEVELOPMENT_STAGE_LABEL, one.development_stage)],
                ["조성이 끝난 만큼", one.development_progress_percent && `${one.development_progress_percent}%`],
                ["분양", sourceWord(one.lot_sales_status_raw, LOT_SALES_LABEL, one.lot_sales_status)],
                ["유치 업종", one.invited_industries_raw && <Lines key="industries">{one.invited_industries_raw}</Lines>],
                ["관리 기관", one.management_agency_name],
                ["시행자", one.developer_name],
                ["지정한 날", day(one.designated_date)],
                ["착공한 날", day(one.construction_start_date)],
                ["준공한 날", day(one.completion_date)],
                ["사업 기간", one.business_period_raw],
                ["근거 법", one.designation_basis_law_raw],
                ["개발 방식", one.development_method_raw],
                ["개발 목적", one.development_purpose_raw && <Lines key="purpose">{one.development_purpose_raw}</Lines>],
              ]}
            />
          </Card>
        </>
      )}
    </Stack>
  );
}

/** Text as its source broke it into lines. */
function Lines({ children }: { children: string }) {
  return <Text lines>{children}</Text>;
}
