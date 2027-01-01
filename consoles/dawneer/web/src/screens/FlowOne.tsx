/** @jsxImportSource @perfectory/ui */
// What is open beside the 데이터 흐름 screen: one dataset with what comes before and after it, or one lane. Each neighbour
// opens in the same place, so staff walk the flow a step at a time.
import { formatClock, formatNumber } from "@perfectory/korean";
import { Card, List, ListRow, Result, Stack, Table, Text, TextButton, TextField } from "@perfectory/ui";
import { getDataCatalogEntityOptions } from "@perfectory/platform/data-catalog/query";
import { useRead } from "@perfectory/ui/read";
import { useState } from "react";

import { type AwsLane, runLaneNow } from "@perfectory/platform/data-catalog";
import { ConfirmAction } from "../components/ConfirmAction";
import { readNow } from "../lib/asks";
import { type Dataset, laneWork } from "../lib/dataFlow";
import { type FlowFocus, flowHref, type FlowTab } from "../lib/routes";
import { runNowProblem, runNowRefusal, runsOf } from "../lib/runNow";
import { refusal } from "../lib/refusal";
import { act } from "../lib/send";
import { One } from "../parts/ListAndOne";
import { Shown } from "../parts/Shown";
import type { Flow } from "./FlowPage";

export function FlowOne({ flow, tab, focus }: { flow: Flow; tab: FlowTab; focus: FlowFocus }) {
  const close = flowHref(tab);
  const dataset = focus.kind === "dataset" ? flow.datasets.find((one) => one.id === focus.id) : undefined;
  const lane = focus.kind === "lane" ? flow.lanes.find((one) => one.lane_id === focus.id) : undefined;
  if (dataset) {
    return (
      <One title={dataset.title} href={close}>
        <DatasetView flow={flow} tab={tab} dataset={dataset} />
      </One>
    );
  }
  if (lane) {
    const { reads, makes } = laneWork(flow.graph, flow.datasets, lane);
    return (
      <One title={workName(makes)} href={close}>
        <Card>
          <LaneRun lane={lane} makes={makes} />
        </Card>
        <Neighbours title="재료" none="밖에서 바로 받아 옵니다." datasets={reads} tab={tab} />
        <Neighbours title="만드는 자료" none="흐름에 적힌 자료가 없습니다." datasets={makes} tab={tab} />
      </One>
    );
  }
  return (
    <One title="없는 자료" href={close}>
      <Card>
        <Result title="데이터 흐름에 없습니다" description="지워졌거나 이름이 바뀌었습니다. 왼쪽에서 이름으로 찾아보세요." />
      </Card>
    </One>
  );
}

/** A lane by what it makes; its id is only what Dagster calls it. */
const workName = ([first, ...rest]: Dataset[]) =>
  first ? `${first.title}${rest.length ? ` 외 ${formatNumber(rest.length)}개` : ""} 만드는 작업` : "자료를 받아 오는 작업";

function DatasetView({ flow, tab, dataset }: { flow: Flow; tab: FlowTab; dataset: Dataset }) {
  const pick = (ids: string[]) => flow.datasets.filter((one) => ids.includes(one.id));
  const lanes = flow.lanes.filter((lane) => dataset.lanes.includes(lane.lane_id));
  return (
    <>
      <Card>
        <Text typography="body-small" color="tertiary">
          {[dataset.stage, dataset.kind, dataset.table].filter(Boolean).join(" · ")}
        </Text>
        <Text as="p" typography="body-small">
          {dataset.about || "설명이 없습니다."}
        </Text>
      </Card>
      <Neighbours title="재료" none="앞 단계가 없습니다. 여기서 시작합니다." datasets={pick(dataset.from)} tab={tab} />
      <Card gap="16">
        <Title>만드는 작업</Title>
        {lanes.length === 0 && (
          <Text as="p" typography="body-small" color="tertiary">
            {`${dataset.made}.`}
          </Text>
        )}
        {lanes.map((lane) => {
          const { makes } = laneWork(flow.graph, flow.datasets, lane);
          return (
            <Stack key={lane.lane_id} gap="8">
              <TextButton size="body-small" href={flowHref(tab, { kind: "lane", id: lane.lane_id })}>
                {makes.length > 1 ? `자료 ${formatNumber(makes.length)}개를 함께 만드는 작업` : "이 자료만 만드는 작업"}
              </TextButton>
              <LaneRun lane={lane} makes={makes} />
            </Stack>
          );
        })}
      </Card>
      <Neighbours title="쓰이는 곳" none="이 자료로 만드는 것이 없습니다." datasets={pick(dataset.to)} tab={tab} />
      {dataset.table && <Columns id={dataset.id} />}
    </>
  );
}

const Title = ({ children }: { children: string }) => (
  <Text as="h2" typography="body" strong>
    {children}
  </Text>
);

function Neighbours({ title, none, datasets, tab }: { title: string; none: string; datasets: Dataset[]; tab: FlowTab }) {
  return (
    <Card>
      <Title>{datasets.length ? `${title} ${formatNumber(datasets.length)}` : title}</Title>
      {datasets.length === 0 ? (
        <Text as="p" typography="body-small" color="tertiary">
          {none}
        </Text>
      ) : (
        <List>
          {datasets.map((one) => (
            <ListRow key={one.id} title={one.title} note={`${one.stage} · ${one.kind}`} href={flowHref(tab, { kind: "dataset", id: one.id })} />
          ))}
        </List>
      )}
    </Card>
  );
}

function Columns({ id }: { id: string }) {
  const read = useRead({ ...getDataCatalogEntityOptions({ query: { urn: id } }), staleTime: 300_000 });
  if (readNow(read)?.fields.length === 0) return null;
  return (
    <Card>
      <Title>표의 칸</Title>
      <Shown read={read} waiting="표의 칸을 불러오는 중" lost={{ title: "표의 칸을 불러오지 못했습니다", why: refusal }}>
        {({ fields }) => (
          <Table
            label="표의 칸"
            rows={fields}
            rowKey={(field) => field.path}
            columns={[
              { title: "칸", rowHeader: true, cell: (field) => field.path },
              { title: "형식", cell: (field) => field.native_type },
            ]}
          />
        )}
      </Shown>
    </Card>
  );
}

/** Run one lane once now. The platform records who asked and why; Dagster starts it within ten minutes. */
function LaneRun({ lane, makes }: { lane: AwsLane; makes: Dataset[] }) {
  const [reason, setReason] = useState("");
  const [until, setUntil] = useState<string>();
  const runs = runsOf(lane.lane_id);
  return (
    <Stack gap="8">
      <Text typography="caption" color="tertiary">
        {`Dagster 에서의 이름 ${lane.lane_id}`}
      </Text>
      <Stack row>
        <ConfirmAction
          label="지금 돌리기"
          title="이 작업을 지금 돌릴까요?"
          size="s"
          now={[
            ["작업", workName(makes)],
            ["Dagster 이름", lane.lane_id],
          ]}
          effects={[
            runs > 1 ? `시도마다 따로 돌아 실행 ${formatNumber(runs)}개가 10분 안에 줄을 서고 하나씩 돕니다.` : "10분 안에 한 번 시작합니다.",
            "누를 때마다 새로 돌고 그만큼 돈이 듭니다.",
            "지금 도는 중인지는 Dagster 화면에서 먼저 확인하세요.",
          ]}
          onConfirm={() =>
            act(
              runLaneNow,
              { path: { lane_id: lane.lane_id }, body: { reason: reason.trim() } },
              {
                done: ({ expires_at }) => {
                  setUntil(expires_at);
                  setReason("");
                },
              },
            )
          }
          refusal={runNowRefusal}
        >
          <TextField label="이유" help="내 이름과 함께 감사 기록에 남습니다." value={reason} onChange={setReason} required check={runNowProblem(reason)} />
        </ConfirmAction>
      </Stack>
      {until && (
        <Text as="p" role="status" typography="body-small" color="positive">
          {`돌려 달라고 적었습니다. ${formatClock(until)}까지 시작합니다.`}
        </Text>
      )}
    </Stack>
  );
}
