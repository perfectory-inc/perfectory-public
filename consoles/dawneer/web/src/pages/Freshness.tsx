/** @jsxImportSource @perfectory/ui */
import { formatAgo } from "@perfectory/korean";
import { Alert, Badge, type BadgeColor, Card, Result, Stack, Table, Text, TextButton } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";

import type { DawneerClient } from "../api/client";
import { BINDING_KIND_LABEL, freshnessRows, PIPELINE_STATUS_LABEL } from "../lib/operations";
import { flowHref } from "../lib/routes";
import { Failed } from "../parts/Failed";

const COLOR: Record<string, BadgeColor> = { failed: "red", stale: "yellow", running: "blue", healthy: "green" };

/** When each source was last taken in and each event last sent, the worst first, as the platform checks it live. */
export function Freshness({ client, openedId }: { client: DawneerClient; openedId: string | undefined }) {
  const read = useQuery({ queryKey: ["pipeline-graph"], queryFn: () => client.pipelineGraph(), refetchInterval: 60_000 });
  const rows = read.data && freshnessRows(read.data);
  if (read.isError && !read.data)
    return (
      <Card>
        <Failed title="기록을 불러오지 못했습니다" why="서버가 답하지 않았습니다. 잠시 뒤 다시 하세요." query={read} />
      </Card>
    );
  return (
    <Card gap="16">
      {read.data?.runtime?.database_ready === false && (
        <Alert color="yellow">기록을 읽지 못해 아래 상태는 확인되지 않았습니다.</Alert>
      )}
      {rows?.length === 0 ? (
        <Result title="지켜보는 자료가 없습니다" />
      ) : (
        <Table
          label="수집·적재 기록"
          rows={rows}
          rowKey={(row) => row.nodeId}
          current={(row) => row.nodeId === openedId}
          columns={[
            {
              title: "자료",
              rowHeader: true,
              wide: true,
              cell: (row) => <TextButton href={flowHref("freshness", { kind: "dataset", id: row.nodeId })}>{row.title}</TextButton>,
            },
            { title: "하는 일", nowrap: true, cell: (row) => row.kinds.map((kind) => BINDING_KIND_LABEL[kind] ?? "그 밖").join(", ") },
            {
              title: "상태",
              nowrap: true,
              cell: (row) => <Badge color={COLOR[row.status] ?? "grey"}>{PIPELINE_STATUS_LABEL[row.status] ?? "모름"}</Badge>,
            },
            { title: "마지막 기록", nowrap: true, cell: (row) => (row.observedAt ? formatAgo(row.observedAt) : "없음") },
          ]}
        />
      )}
      {read.isError && (
        <Stack>
          <Text role="alert" typography="body-small" color="danger">
            새로 읽지 못했습니다. 위의 것은 조금 전 기록입니다.
          </Text>
        </Stack>
      )}
    </Card>
  );
}
