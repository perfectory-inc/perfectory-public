/** @jsxImportSource @perfectory/ui */
// 데이터 흐름: where the data is, what it is made from, and which lane makes it. A lane's runs, logs and checks are
// Dagster's own screen, never copied here.
import { formatNumber } from "@perfectory/korean";
import { Card, SearchField, SegmentedControl, Select, Stack, TextButton } from "@perfectory/ui";
import { awsLanesOptions, pipelineGraphOptions } from "@perfectory/platform/data-catalog/query";
import { Read, useRead } from "@perfectory/ui/read";
import { uniq } from "es-toolkit";
import { useRouter } from "next/navigation";
import { type ReactNode, useMemo, useState } from "react";

import type { AwsLane, DataStatus, PipelineGraph } from "@perfectory/platform/data-catalog";
import { type Dataset, datasetsOf, findDatasets, STAGES, type Stage } from "../lib/dataFlow";
import { FLOW_TABS, type FlowFocus, flowHref, type FlowTab } from "../lib/routes";
import { readNow } from "../lib/asks";
import { noRight, refusal } from "../lib/refusal";
import { ListAndOne } from "../parts/ListAndOne";
import { Screen } from "../parts/Screen";
import { Held, Shown } from "../parts/Shown";
import { DataStatusTab, StateBadge, useDataStatus } from "./DataStatusTab";
import { FlowOne } from "./FlowOne";

const options = <Word extends string>(words: readonly Word[]) => words.map((word) => ({ value: word, label: word }));

export interface Flow {
  graph: PipelineGraph;
  lanes: AwsLane[];
  datasets: Dataset[];
}

/** Two tabs on the left, and beside them the dataset or lane the address names. */
export function FlowPage({ tab, focus }: { tab: FlowTab; focus: FlowFocus | null }) {
  const router = useRouter();
  const lanesRead = useRead({ ...awsLanesOptions(), staleTime: 300_000 });
  // The states are read without the graph, the largest answer there is.
  const graphRead = useRead(tab === "catalog" || focus ? { ...pipelineGraphOptions(), staleTime: 300_000 } : null);
  const lanes = readNow(lanesRead)?.lanes;
  const graph = readNow(graphRead);
  const made = useMemo<Flow | undefined>(() => graph && lanes && { graph, lanes, datasets: datasetsOf(graph, lanes) }, [graph, lanes]);
  const flow = Read.all([graphRead, lanesRead]).flatMap(() => (made ? Read.of(made) : Read.waiting));
  const status = useDataStatus();
  const judged = readNow(status);
  const states = judged?.current ? judged.datasets : undefined;
  const shown = (what: (flow: Flow) => ReactNode) => (
    <Shown
      read={flow}
      waiting="데이터 흐름을 불러오는 중"
      lost={{ title: "데이터 흐름을 불러오지 못했습니다", why: (error) => refusal(error, { 403: noRight("데이터 흐름을 볼") }) }}
    >
      {what}
    </Shown>
  );
  return (
    <ListAndOne
      list={
        <Screen
          title="데이터 흐름"
          note="공공 자료를 받아 정리하고, 합친 뒤 화면에서 쓸 파일로 만들어 서비스에 내보냅니다. 실행 기록은 Dagster 화면에서 봅니다."
        >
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
            <Card gap="16">{shown(({ datasets }) => <DatasetTable datasets={datasets} states={states} openedId={focus?.id} />)}</Card>
          )}
        </Screen>
      }
      one={focus && shown((all) => <FlowOne key={`${focus.kind}/${focus.id}`} flow={all} tab={tab} focus={focus} />)}
    />
  );
}

/** Every dataset in the order data goes through the steps, found by name, step and what makes it. */
function DatasetTable({
  datasets,
  states,
  openedId,
}: {
  datasets: Dataset[];
  /** Only when they were judged just now. */
  states: DataStatus["datasets"] | undefined;
  openedId: string | undefined;
}) {
  const [shown, setShown] = useState<{ words: string; stage?: Stage | undefined; made?: string | undefined }>({ words: "" });
  const show = (change: Partial<typeof shown>) => setShown({ ...shown, ...change });
  const { words, stage, made } = shown;
  const found = findDatasets(datasets, words).filter((one) => (!stage || one.stage === stage) && (!made || one.made === made));
  return (
    <>
      <Stack row wrap gap="8">
        <SearchField label="이름이나 설명" value={words} onSearch={(value) => show({ words: value })} />
        <Select label="단계" none="모두" value={stage} options={options(STAGES)} onChange={(value) => show({ stage: value })} />
        <Select
          label="만드는 방법"
          none="모두"
          value={made}
          options={options(uniq(datasets.map((one) => one.made)))}
          onChange={(value) => show({ made: value })}
        />
      </Stack>
      <Held
        rows={found}
        none="맞는 자료가 없습니다"
        label="자료"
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
    </>
  );
}
