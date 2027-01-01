/** @jsxImportSource @perfectory/ui */
// 자료 상태: whether each source's data is as it should be. A judgement that is not recent is not shown: it says nothing
// of now.
import { formatAgo, formatDay, formatNumber } from "@perfectory/korean";
import { Accordion, Alert, Badge, type BadgeColor, Card, type Column, Result, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { dataStatusOptions } from "@perfectory/platform/data-catalog/query";
import { Read, readOf } from "@perfectory/ui/read";

import type { AwsLane, DataState, DataStatus } from "@perfectory/platform/data-catalog";
import { countStates, DATA_STATE_WORD, DATA_STATES, type DataLine, dataLines } from "../lib/dataStatus";
import { flowHref } from "../lib/routes";
import { noRight, refusal } from "../lib/refusal";
import { Shown } from "../parts/Shown";

const COLOR: Record<DataState, BadgeColor> = { failed: "red", late: "yellow", paused: "grey", unjudged: "blue", ok: "green", not_collected: "grey" };

export const StateBadge = ({ state }: { state: DataState }) => <Badge color={COLOR[state]}>{DATA_STATE_WORD[state]}</Badge>;

/** How each source stands. A judgement that cannot be read again is not how things are now, so it goes. */
export function useDataStatus(): Read<DataStatus> {
  const query = useQuery({ ...dataStatusOptions(), refetchInterval: 60_000 });
  const { isError, error, refetch } = query;
  return isError ? new Read({ is: "lost", lost: { error, again: () => void refetch() } }) : readOf(query);
}

interface Beside {
  /** What can be opened beside the list; not every work the judge names is a lane. */
  lanes: AwsLane[] | undefined;
  openedId: string | undefined;
}

/** Every source's state, the bad ones first; `openedId` is the lane open beside it. */
export function DataStatusTab({ read, ...beside }: { read: Read<DataStatus> } & Beside) {
  return (
    <Shown
      read={read}
      waiting="자료 상태를 불러오는 중"
      lost={{ title: "자료 상태를 불러오지 못했습니다", why: (error) => refusal(error, { 403: noRight("자료 상태를 볼") }) }}
    >
      {(status) =>
        status.current ? (
          <Lines status={status} {...beside} />
        ) : (
          <Alert color="yellow" title="지금 확인하지 못했습니다">
            {status.judged_at ? `마지막으로 확인한 때는 ${formatAgo(status.judged_at)}입니다.` : "아직 한 번도 확인하지 않았습니다."}
          </Alert>
        )
      }
    </Shown>
  );
}

function Lines({ status, lanes, openedId }: { status: DataStatus } & Beside) {
  const lines = dataLines(status);
  const counts = countStates(lines);
  const left = lines.filter((line) => line.state === "not_collected");
  return (
    <>
      <Stack gap="4">
        <Text as="p" typography="body-small" strong>
          {`자료 ${formatNumber(lines.length)}가지: ${DATA_STATES.map((state) => `${DATA_STATE_WORD[state]} ${formatNumber(counts[state])}`).join(", ")}`}
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          {[status.judged_at && `${formatAgo(status.judged_at)} 확인했습니다.`, status.paused && `자동 실행은 ${status.paused}`].filter(Boolean).join(" ")}
        </Text>
      </Stack>
      {status.steps.length > 0 && <Steps steps={status.steps} lanes={lanes} openedId={openedId} />}
      <Card gap="16">
        <Text as="h2" typography="body" strong>
          자료마다의 상태
        </Text>
        {lines.length === 0 ? (
          <Result title="지켜보는 자료가 없습니다" />
        ) : (
          <Table
            label="자료 상태"
            rows={lines.filter((line) => line.state !== "not_collected")}
            rowKey={(line) => line.name}
            current={(line) => line.lane !== null && line.lane === openedId}
            columns={columns(status.paused, lanes)}
          />
        )}
        {left.length > 0 && (
          <Accordion
            level={3}
            items={[
              {
                id: "left",
                title: `받지 않는 자료 ${formatNumber(left.length)}가지`,
                summary: "까닭과 함께 봅니다",
                children: (
                  <Table
                    label="받지 않는 자료"
                    rows={left}
                    rowKey={(line) => line.name}
                    columns={[
                      { title: "자료", rowHeader: true, wide: true, cell: (line) => line.name },
                      { title: "까닭", wide: true, cell: (line) => line.why || "적힌 까닭이 없습니다" },
                    ]}
                  />
                ),
              },
            ]}
          />
        )}
      </Card>
    </>
  );
}

const Name = ({ name, lane, lanes }: { name: string; lane: string | null; lanes: Beside["lanes"] }) =>
  lane && lanes?.some((one) => one.lane_id === lane) ? <TextButton href={flowHref("status", { kind: "lane", id: lane })}>{name}</TextButton> : name;

/** `paused` is said once above the list, so a line that only waits for it does not say it again. */
const columns = (paused: DataStatus["paused"], lanes: Beside["lanes"]): Column<DataLine>[] => [
  { title: "자료", rowHeader: true, wide: true, cell: (line) => <Name name={line.name} lane={line.lane} lanes={lanes} /> },
  {
    title: "상태",
    wide: true,
    cell: ({ state, why }) => (
      <Stack gap="4">
        <Stack row wrap gap="8" align="center">
          <StateBadge state={state} />
          {paused && (state === "failed" || state === "late") && (
            <Text typography="caption" color="tertiary">
              자동 실행은 멈춰 둠
            </Text>
          )}
        </Stack>
        {why && why !== paused && (
          <Text typography="caption" color="secondary">
            {why}
          </Text>
        )}
      </Stack>
    ),
  },
  { title: "새 자료가 온 날", nowrap: true, cell: ({ newestAt }) => (newestAt ? formatAgo(newestAt) : "아직 없음") },
  { title: "자료의 기준일", nowrap: true, cell: ({ asOf }) => (asOf ? formatDay(asOf) : "밝히지 않음") },
  { title: "나오는 주기", nowrap: true, cell: ({ cadence }) => cadence || "모름" },
  { title: "쓰이는 화면", wide: true, cell: ({ screens }) => shownOn(screens) },
];

const shownOn = (screens: string[]) =>
  screens.length === 0 ? "아직 없음" : screens.slice(0, 3).join(", ") + (screens.length > 3 ? ` 외 ${formatNumber(screens.length - 3)}곳` : "");

/** What is made of the sources and is not as it should be. */
function Steps({ steps, lanes, openedId }: { steps: DataStatus["steps"] } & Beside) {
  return (
    <Card gap="16">
      <Text as="h2" typography="body" strong>
        받은 뒤의 일 가운데 볼 것
      </Text>
      <Table
        label="받은 뒤의 일 가운데 볼 것"
        rows={steps}
        rowKey={(step) => step.lane}
        current={(step) => step.lane === openedId}
        columns={[
          { title: "하는 일", rowHeader: true, wide: true, cell: (step) => <Name name={step.name} lane={step.lane} lanes={lanes} /> },
          { title: "상태", nowrap: true, cell: (step) => <StateBadge state={step.state} /> },
          { title: "까닭", wide: true, cell: (step) => step.why },
        ]}
      />
    </Card>
  );
}
