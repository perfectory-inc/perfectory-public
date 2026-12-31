/** @jsxImportSource @perfectory/ui */
import { formatArea, formatDay, formatNumber, formatTime } from "@perfectory/korean";
import { Card, InfoList, Result, SearchField, Select, Skeleton, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { queryOptions, skipToken, useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient } from "../api/client";
import { COMPLEX_KIND_LABEL, DEVELOPMENT_STAGE_LABEL, LOT_SALES_LABEL, label, sourceWord } from "../lib/catalogLabels";
import { type ComplexFilter, complexesFound, sidosOf } from "../lib/complexes";
import { Failed } from "../parts/Failed";
import { ListAndOne, One } from "../parts/ListAndOne";
import { PageButtons } from "../parts/PageButtons";
import { noRight, refusal } from "../lib/refusal";

const PAGE_SIZE = 50;
const STAGES = Object.entries(DEVELOPMENT_STAGE_LABEL).map(([value, label]) => ({ value, label }));

const complexRefusal = (error: Error) => refusal(error, { 403: noRight("산업단지를 볼") });
const areaText = (area: string | null | undefined) => area && formatArea(Number(area));
const day = (date: string | null | undefined) => date && formatDay(date);

/** Every complex, which the list picks from and the opened one is found in. It changes with a designation. */
const complexesRead = (client: DawneerClient) =>
  queryOptions({ queryKey: ["complexes"], queryFn: () => client.complexes(), staleTime: 300_000 });

/** The industrial complexes, searchable, with the one opened beside them. */
export function ComplexesPage({ client, complexId }: { client: DawneerClient; complexId: string | null }) {
  return (
    <ListAndOne
      list={<ComplexList client={client} openedId={complexId} />}
      one={complexId && <ComplexView key={complexId} client={client} complexId={complexId} />}
    />
  );
}

function ComplexList({ client, openedId }: { client: DawneerClient; openedId: string | null }) {
  const [filter, setFilter] = useState<ComplexFilter>({});
  const [page, setPage] = useState(0);
  const list = useQuery(complexesRead(client));
  const sidos = sidosOf(list.data ?? []);
  const found = list.data && complexesFound(list.data, filter);
  const shown = found?.slice(page * PAGE_SIZE, (page + 1) * PAGE_SIZE);
  const show = (change: ComplexFilter) => {
    setFilter({ ...filter, ...change });
    setPage(0);
  };

  return (
    <Stack as="section" gap="16">
      <Text as="h1" typography="title">
        산업단지
      </Text>
      <Card gap="16">
        <Stack row wrap gap="8">
          <SearchField label="이름이나 단지 번호" value={filter.q ?? ""} onSearch={(q) => show({ q })} />
          <Select label="시도" none="모두" value={filter.sidoCode} options={sidos} onChange={(sidoCode) => show({ sidoCode })} />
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
        {list.isError ? (
          <Failed title="산업단지를 불러오지 못했습니다" why={complexRefusal(list.error)} query={list} />
        ) : found?.length === 0 ? (
          <Result title="그런 산업단지가 없습니다" />
        ) : (
          <Table
            label="산업단지"
            rows={shown}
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
        {found && shown && shown.length > 0 && (
          <Text typography="caption" color="tertiary">
            모두 {formatNumber(found.length)}개 가운데 {formatNumber(page * PAGE_SIZE + 1)}–{formatNumber(page * PAGE_SIZE + shown.length)}
          </Text>
        )}
        <PageButtons
          previous={page > 0 && (() => setPage(page - 1))}
          next={found && found.length > (page + 1) * PAGE_SIZE && (() => setPage(page + 1))}
        />
      </Card>
    </Stack>
  );
}

/** One complex, with everything its source says of it. */
function ComplexView({ client, complexId }: { client: DawneerClient; complexId: string }) {
  const list = useQuery(complexesRead(client));
  const listed = list.data?.find((one) => one.complex_id === complexId);
  const key = listed?.profile_object_key;
  const complex = useQuery({
    queryKey: ["complex", key],
    queryFn: key ? () => client.complexProfile(key) : skipToken,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const one = complex.data;
  const failed = [list, complex].find((read) => read.isError);
  return (
    <One title={listed?.name} href="/complexes">
      {failed?.error ? (
        <Failed title="산업단지를 불러오지 못했습니다" why={complexRefusal(failed.error)} query={failed} />
      ) : list.data && !listed ? (
        <Result title="없는 산업단지입니다" />
      ) : !one ? (
        <div role="progressbar" aria-busy="true" aria-label="산업단지를 불러오는 중">
          <Skeleton size="block" />
        </div>
      ) : (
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
      )}
    </One>
  );
}

/** Text as its source broke it into lines. */
function Lines({ children }: { children: string }) {
  return <Text lines>{children}</Text>;
}
