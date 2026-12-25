/** @jsxImportSource @perfectory/ui */
// 감사 기록: every change to the platform, one row each, by account, by object and by time; a row opens to what changed,
// why, how it was applied and the rest of its change. It is read only here: the actions it records write it, and an
// export is one of them.
import { formatNumber, formatTime, koreaToday } from "@perfectory/korean";
import {
  Badge,
  Button,
  Card,
  Checkbox,
  DatePicker,
  InfoList,
  Result,
  SearchField,
  Select,
  Skeleton,
  Stack,
  Table,
  Text,
  TextButton,
} from "@perfectory/ui";
import { useInfiniteQuery, useMutation, useQuery } from "@tanstack/react-query";
import { useState } from "react";

import { ApiError, type AuditEvent, type DawneerClient } from "../api/client";
import {
  ACTION_LABELS,
  type AuditFilter,
  actionText,
  actorText,
  appliedViaHref,
  appliedViaText,
  auditQuery,
  changedKeys,
  IMPORT_STATE,
  objectText,
  RESULT_LABELS,
  resultText,
  SOURCE_LABELS,
  sourceText,
} from "../lib/audit";
import { useStaffNames } from "../lib/staffNames";
import { Failed } from "../parts/Failed";

const PAGE_SIZE = 100;
const RESULT_COLOR: Record<string, "green" | "red"> = { succeeded: "green", failed: "red", refused: "red" };

const options = (labels: Record<string, string>) => Object.entries(labels).map(([value, label]) => ({ value, label }));

const refusal = (error: Error) =>
  error instanceof ApiError && error.status === 403
    ? "감사 기록을 볼 권한이 없습니다."
    : "서버가 답하지 않았습니다. 잠시 뒤 다시 하세요.";

export function AuditPage({
  client,
  actor,
  objectType,
  objectId,
}: {
  client: DawneerClient;
  actor: string | null;
  objectType: string | null;
  objectId: string | null;
}) {
  const [filter, setFilter] = useState<AuditFilter>({
    actor: actor ?? undefined,
    objectType: objectType ?? undefined,
    objectId: objectId ?? undefined,
  });
  const [opened, setOpened] = useState<number | null>(null);
  const show = (change: AuditFilter) => {
    setFilter({ ...filter, ...change });
    setOpened(null);
  };
  const events = useInfiniteQuery({
    queryKey: ["audit-events", filter],
    initialPageParam: null as number | null,
    queryFn: ({ pageParam }) =>
      client.auditEvents(
        auditQuery(filter, {
          limit: String(PAGE_SIZE),
          ...(pageParam === null ? {} : { before_seq: String(pageParam) }),
        }),
      ),
    getNextPageParam: (last) => last.next_before_seq ?? null,
  });
  const rows = events.data?.pages.flatMap((page) => page.events);
  const staffName = useStaffNames(client, rows?.map((event) => event.actor_subject) ?? []);
  // Every row of one person's record is theirs, so the first says who they are.
  const actor_subject = rows?.find((event) => event.actor_staff_id === filter.actor)?.actor_subject ?? null;
  const one = [
    filter.actor && filter.actor !== "me" && actorText({ actor_kind: "staff", actor_staff_id: filter.actor, actor_subject }, staffName),
    filter.actorExternal && actorText({ actor_kind: "unlinked", actor_external: filter.actorExternal }, staffName),
    filter.objectType && objectText(filter.objectType, filter.objectId ?? "", rows?.[0]?.action),
  ].filter(Boolean);

  return (
    <Stack as="section" gap="16">
      <Stack gap="4">
        <Text as="h1" typography="title">
          감사 기록
        </Text>
        <Text as="p" typography="body-small" color="tertiary">
          누가 언제 무엇을 보고 바꾸었는지 남긴 기록입니다. 고치거나 지울 수 없습니다.
        </Text>
      </Stack>
      <Card gap="16">
        <Stack row wrap gap="8">
          <Checkbox
            label="내가 한 것만"
            checked={filter.actor === "me"}
            onChange={(mine) => show({ actor: mine ? "me" : undefined, actorExternal: undefined })}
          />
          <Select label="어디서" none="모두" value={filter.source} options={options(SOURCE_LABELS)} onChange={(source) => show({ source })} />
          <Select label="한 일" none="모두" value={filter.action} options={options(ACTION_LABELS)} onChange={(action) => show({ action })} />
          <Select label="결과" none="모두" value={filter.result} options={options(RESULT_LABELS)} onChange={(result) => show({ result })} />
          <DatePicker label="이 날부터" value={filter.from} onChange={(from) => show({ from })} />
          <DatePicker label="이 날까지" value={filter.to} onChange={(to) => show({ to })} />
          {!filter.objectType && (
            <SearchField label="대상 번호" value={filter.objectId ?? ""} onSearch={(id) => show({ objectId: id || undefined })} />
          )}
        </Stack>
        {one.length > 0 && (
          <Text typography="body-small">
            {one.join(", ")}의 기록만 보는 중{" "}
            <TextButton
              onPress={() => show({ actor: undefined, actorExternal: undefined, objectType: undefined, objectId: undefined })}
            >
              풀기
            </TextButton>
          </Text>
        )}
        {events.isError ? (
          <Failed title="감사 기록을 불러오지 못했습니다" why={refusal(events.error)} query={events} />
        ) : rows?.length === 0 ? (
          <Result title="그런 기록이 없습니다" />
        ) : (
          <Table
            label="감사 기록"
            rows={rows}
            rowKey={(event) => event.seq}
            opened={(event) => opened === event.seq && <EventDetail client={client} event={event} />}
            columns={[
              {
                title: "한 일",
                rowHeader: true,
                nowrap: true,
                cell: (event) => (
                  <TextButton
                    expanded={opened === event.seq}
                    onPress={() => setOpened(opened === event.seq ? null : event.seq)}
                  >
                    {actionText(event.action)}
                  </TextButton>
                ),
              },
              { title: "언제", nowrap: true, cell: (event) => formatTime(event.occurred_at) },
              {
                title: "누가",
                nowrap: true,
                cell: (event) => {
                  const { actor_staff_id: staff, actor_external: external, actor_kind: kind } = event;
                  if (!staff && (!external || kind === "system")) return actorText(event, staffName);
                  return (
                    <TextButton
                      color="neutral"
                      onPress={() => show(staff ? { actor: staff, actorExternal: undefined } : { actor: undefined, actorExternal: external ?? undefined })}
                    >
                      {actorText(event, staffName)}
                    </TextButton>
                  );
                },
              },
              {
                title: "무엇을",
                wide: true,
                cell: (event) => (
                  <TextButton
                    color="neutral"
                    title={event.object_id}
                    onPress={() => show({ objectType: event.object_type, objectId: event.object_id })}
                  >
                    {objectText(event.object_type, event.object_id, event.action)}
                  </TextButton>
                ),
              },
              {
                title: "결과",
                nowrap: true,
                cell: (event) => <Badge color={RESULT_COLOR[event.result] ?? "grey"}>{resultText(event.result)}</Badge>,
              },
              { title: "어디서", nowrap: true, cell: (event) => sourceText(event.source) },
            ]}
          />
        )}
        <Stack row wrap gap="8">
          {events.hasNextPage && (
            <Button size="s" color="neutral" variant="weak" loading={events.isFetchingNextPage} onPress={() => void events.fetchNextPage()}>
              더 보기
            </Button>
          )}
          <Download client={client} filter={filter} />
        </Stack>
      </Card>
      <ImportStatus client={client} />
    </Stack>
  );
}

const FORMATS = [
  ["csv", "표로 내려받기"],
  ["jsonl", "원본으로 내려받기"],
] as const;

/** The rows of the filter as a file. */
function Download({ client, filter }: { client: DawneerClient; filter: AuditFilter }) {
  const download = useMutation({
    mutationFn: async (format: (typeof FORMATS)[number][0]) => {
      const url = URL.createObjectURL(await client.exportAudit(auditQuery(filter, { format })));
      const link = document.createElement("a");
      link.href = url;
      link.download = `audit-${koreaToday()}.${format}`;
      link.click();
      URL.revokeObjectURL(url);
    },
  });
  return (
    <>
      {FORMATS.map(([format, label]) => (
        <Button
          key={format}
          size="s"
          color="neutral"
          variant="weak"
          loading={download.isPending && download.variables === format}
          onPress={() => download.mutate(format)}
        >
          {label}
        </Button>
      ))}
      {download.isError && (
        <Text role="alert" typography="body-small" color="danger">
          내려받지 못했습니다. {refusal(download.error)}
        </Text>
      )}
      {download.isSuccess && (
        <Text role="status" typography="body-small" color="tertiary">
          내려받았습니다. 내려받은 것도 기록에 남습니다.
        </Text>
      )}
    </>
  );
}

function EventDetail({ client, event }: { client: DawneerClient; event: AuditEvent }) {
  const changes = changedKeys(event.before, event.after);
  const via = appliedViaHref(event.applied_via_kind, event.applied_via_ref);
  const applied = event.applied_via_kind && appliedViaText(event.applied_via_kind, event.applied_via_ref);
  return (
    <Stack gap="16">
      <InfoList
        rows={[
          ["이유", event.reason],
          event.error && ["실패한 이유", event.error],
          applied && [
            "바뀐 길",
            via ? (
              <TextButton key="via" href={via} newWindow>
                {applied}
              </TextButton>
            ) : (
              applied
            ),
          ],
          !event.actor_verified && event.actor_kind !== "system" && ["한 사람", "적힌 이름만 있고 확인하지 못했습니다"],
          event.on_behalf_of && ["대신 한 것", event.on_behalf_of],
          [
            "대상 번호",
            event.object_type === "listing" ? (
              <TextButton key="listing" href={`#/listings/${event.object_id}`}>
                {event.object_id}
              </TextButton>
            ) : (
              event.object_id
            ),
          ],
          ["기록 번호", formatNumber(event.seq)],
        ]}
      />
      {changes.length > 0 && (
        <Table
          label="바뀐 값"
          fit
          rows={changes}
          rowKey={(change) => change.key}
          columns={[
            { title: "바뀐 것", rowHeader: true, nowrap: true, cell: (change) => change.key },
            { title: "앞", cell: (change) => <Text lines>{change.before ?? "없음"}</Text> },
            { title: "뒤", cell: (change) => <Text lines>{change.after ?? "없음"}</Text> },
          ]}
        />
      )}
      {event.change_id && <ChangeChain client={client} changeId={event.change_id} seq={event.seq} />}
    </Stack>
  );
}

/** The other events of the same change, oldest first: the request, its switch, its deploy, ... */
function ChangeChain({ client, changeId, seq }: { client: DawneerClient; changeId: string; seq: number }) {
  const chain = useQuery({
    queryKey: ["audit-change", changeId],
    queryFn: () => client.auditEvents(auditQuery({ changeId }, { limit: "50" })),
  });
  if (chain.isPending) return <Skeleton />;
  if (chain.isError) return <Failed title="함께 일어난 일을 불러오지 못했습니다" why={refusal(chain.error)} query={chain} />;
  const others = chain.data.events.filter((event) => event.seq !== seq).reverse();
  if (others.length === 0) return null;
  return (
    <Stack gap="4">
      <Text as="h2" typography="body-small" strong>
        함께 일어난 일
      </Text>
      <Stack as="ul" gap="4">
        {others.map((event) => (
          <li key={event.seq}>
            <Text typography="body-small">
              {[formatTime(event.occurred_at), sourceText(event.source), actionText(event.action), resultText(event.result)].join(" · ")}
            </Text>
          </li>
        ))}
      </Stack>
    </Stack>
  );
}

/** How far the rows of other systems have come in, and when the record was last sealed against change. */
function ImportStatus({ client }: { client: DawneerClient }) {
  const status = useQuery({ queryKey: ["audit-import-status"], queryFn: () => client.auditImportStatus() });
  const digest = status.data?.latest_digest;
  return (
    <Card>
      <Text as="h2" typography="body" strong>
        다른 곳에서 가져오는 기록
      </Text>
      {status.isError ? (
        <Failed title="가져온 상태를 불러오지 못했습니다" why={refusal(status.error)} query={status} />
      ) : (
        <>
          {status.data?.sources.length === 0 ? (
            <Text as="p" typography="body-small" color="tertiary">
              아직 가져온 기록이 없습니다.
            </Text>
          ) : (
            <Table
              label="다른 곳에서 가져오는 기록"
              fit
              rows={status.data?.sources}
              rowKey={(source) => source.source}
              columns={[
                { title: "어디서", rowHeader: true, nowrap: true, cell: (source) => sourceText(source.source) },
                {
                  title: "상태",
                  nowrap: true,
                  cell: (source) => {
                    const [color, label] = IMPORT_STATE[source.state] ?? ["grey", source.state];
                    return <Badge color={color}>{label}</Badge>;
                  },
                },
                { title: "마지막으로 가져온 때", nowrap: true, cell: (source) => formatTime(source.advanced_at) },
              ]}
            />
          )}
          {status.data && (
            <Text as="p" typography="caption" color="tertiary">
              {digest
                ? `${formatTime(digest.made_at)}에 ${formatNumber(digest.row_count)}줄을 고칠 수 없게 묶었습니다. ${
                    digest.rekor_log_index == null ? "바깥의 공개 장부에는 아직 올리지 않았습니다." : "바깥의 공개 장부에도 올렸습니다."
                  }`
                : "아직 고칠 수 없게 묶은 줄이 없습니다."}
            </Text>
          )}
        </>
      )}
    </Card>
  );
}
