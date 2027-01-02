/** @jsxImportSource @perfectory/ui */
// 데이터 흐름: where the data is, what it is made from, and which lane makes it. A lane's runs, logs and checks are
// Dagster's own screen, never copied here.
import { formatNumber } from "@perfectory/korean";
import { Card, Result, SearchField, SegmentedControl, Select, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { uniq } from "es-toolkit";
import { useRouter } from "next/navigation";
import { useMemo, useState } from "react";

import type { AwsLane, DataStatus, DawneerClient, PipelineGraph } from "../api/client";
import { type Dataset, datasetsOf, findDatasets, STAGES, type Stage } from "../lib/dataFlow";
import { FLOW_TABS, type FlowFocus, flowHref, type FlowTab } from "../lib/routes";
import { Failed } from "../parts/Failed";
import { ListAndOne } from "../parts/ListAndOne";
import { PageButtons } from "../parts/PageButtons";
import { DataStatusTab, StateBadge, useDataStatus } from "./DataStatusTab";
import { FlowOne } from "./FlowOne";
import { noRight, refusal } from "../lib/refusal";

const PAGE = 50;
const options = <Word extends string>(words: readonly Word[]) => words.map((word) => ({ value: word, label: word }));

export interface Flow {
  graph: PipelineGraph;
  lanes: AwsLane[];
  datasets: Dataset[];
}

/** Two tabs on the left, and beside them the dataset or lane the address names. */
export function FlowPage({ client, tab, focus }: { client: DawneerClient; tab: FlowTab; focus: FlowFocus | null }) {
  const router = useRouter();
  const lanesRead = useQuery({ queryKey: ["lanes"], queryFn: () => client.lanes(), staleTime: 300_000 });
  // The states are read without the graph, the largest answer there is.
  const graphRead = useQuery({
    queryKey: ["pipeline-graph"],
    queryFn: () => client.pipelineGraph(),
    enabled: tab === "catalog" || focus !== null,
    staleTime: 300_000,
  });
  const lanes = lanesRead.data?.lanes;
  const graph = graphRead.data;
  const flow = useMemo<Flow | undefined>(() => graph && lanes && { graph, lanes, datasets: datasetsOf(graph, lanes) }, [graph, lanes]);
  const status = useDataStatus(client);
  const states = status.data?.current && !status.isError ? status.data.datasets : undefined;
  const unread = [graphRead, lanesRead].find((read) => read.isError);
  const failed = unread?.error && (
    <Failed title="데이터 흐름을 불러오지 못했습니다" why={refusal(unread.error, { 403: noRight("데이터 흐름을 볼") })} query={unread} />
  );
  return (
    <ListAndOne
      list={
        <Stack as="section" gap="16">
          <Stack gap="4">
            <Text as="h1" typography="title">
              데이터 흐름
            </Text>
            <Text as="p" typography="body-small" color="tertiary">
              공공 자료를 받아 정리하고, 합친 뒤 화면에서 쓸 파일로 만들어 서비스에 내보냅니다. 실행 기록은 Dagster 화면에서 봅니다.
            </Text>
          </Stack>
          <Stack row>
            <SegmentedControl
              label="볼 것"
              value={tab}
              items={FLOW_TABS.map(({ id, label }) => ({ value: id, label }))}
              onChange={(to) => {
                router.push(flowHref(to));
              }}
            />
          </Stack>
          {tab === "status" ? (
            <DataStatusTab read={status} lanes={lanes} openedId={focus?.id} />
          ) : (
            <Card gap="16">{failed || <DatasetTable datasets={flow?.datasets} states={states} openedId={focus?.id} />}</Card>
          )}
        </Stack>
      }
      one={focus && (failed || <FlowOne key={`${focus.kind}/${focus.id}`} client={client} flow={flow} tab={tab} focus={focus} />)}
    />
  );
}

/** Every dataset in the order data goes through the steps, found by name, step and what makes it. */
function DatasetTable({
  datasets,
  states,
  openedId,
}: {
  datasets: Dataset[] | undefined;
  /** Only when they were judged just now. */
  states: DataStatus["datasets"] | undefined;
  openedId: string | undefined;
}) {
  const [shown, setShown] = useState<{ words: string; stage?: Stage | undefined; made?: string | undefined; from: number }>({ words: "", from: 0 });
  const show = (change: Partial<typeof shown>) => setShown({ ...shown, from: 0, ...change });
  const { words, stage, made, from } = shown;
  const found =
    datasets && findDatasets(datasets, words).filter((one) => (!stage || one.stage === stage) && (!made || one.made === made));
  return (
    <>
      <Stack row wrap gap="8">
        <SearchField label="이름이나 설명" value={words} onSearch={(value) => show({ words: value })} />
        <Select label="단계" none="모두" value={stage} options={options(STAGES)} onChange={(value) => show({ stage: value })} />
        <Select
          label="만드는 방법"
          none="모두"
          value={made}
          options={options(uniq((datasets ?? []).map((one) => one.made)))}
          onChange={(value) => show({ made: value })}
        />
      </Stack>
      {found?.length === 0 ? (
        <Result title="맞는 자료가 없습니다" />
      ) : (
        <Table
          label="자료"
          rows={found?.slice(from, from + PAGE)}
          rowKey={(one) => one.id}
          current={(one) => one.id === openedId}
          columns={[
            {
              title: "자료",
              rowHeader: true,
              wide: true,
              cell: (one) => <TextButton href={flowHref("catalog", { kind: "dataset", id: one.id })}>{one.title}</TextButton>,
            },
            ...(states
              ? [
                  {
                    title: "상태",
                    nowrap: true,
                    cell: ({ id }: Dataset) => {
                      const state = states[id];
                      return state ? <StateBadge state={state} /> : "-";
                    },
                  },
                ]
              : []),
            { title: "단계", nowrap: true, cell: (one) => one.stage },
            { title: "만드는 방법", nowrap: true, cell: (one) => one.made },
            { title: "재료", align: "end", nowrap: true, cell: (one) => formatNumber(one.from.length) },
            { title: "쓰이는 곳", align: "end", nowrap: true, cell: (one) => formatNumber(one.to.length) },
          ]}
        />
      )}
      {found && found.length > 0 && (
        <Stack row wrap gap="12" align="center">
          <Text typography="body-small" color="tertiary">
            {`${formatNumber(found.length)}개 가운데 ${formatNumber(from + 1)}~${formatNumber(Math.min(from + PAGE, found.length))}번째`}
          </Text>
          <PageButtons
            previous={from > 0 && (() => setShown({ ...shown, from: from - PAGE }))}
            next={from + PAGE < found.length && (() => setShown({ ...shown, from: from + PAGE }))}
          />
        </Stack>
      )}
    </>
  );
}
