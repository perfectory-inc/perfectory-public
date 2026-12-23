import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import type { ConsentTerms, DawneerClient, TermsDraft } from "../api/client";
import { ApiError } from "../api/client";
import { ConfirmAction } from "../components/ConfirmAction";
import {
  changedLines,
  koreaToday,
  TERMS_KIND_LABEL,
  TERMS_STATUS_LABEL,
  type TermsStatus,
  termsStatuses,
} from "../lib/terms";

const message = (error: unknown) =>
  error instanceof ApiError ? `${error.message} (${error.status})` : String((error as Error)?.message ?? error);

const DECISION_LABEL = { approved: "승인(게시)", withdrawn: "철회" } as const;

const EMPTY: ConsentTerms = {
  terms_id: "",
  kind: "terms_of_service",
  title: "",
  effective_from: "",
  major: true,
  body: "",
  recipients: [],
  refusal_right: "",
  refusal_consequence: "",
};

/** What the form is writing: a new draft, or a revision of an open one. */
type Editing = { draftId: string | null; version: ConsentTerms };

/**
 * The member service's terms. Staff write a draft here and approve its latest revision (one staff member may do both,
 * owner 2026-12-21), and the approved version is published on its effective date; published versions never change (the
 * database refuses). The member service checks the staff role and that nothing is left to confirm.
 */
export function TermsPage({ client, me }: { client: DawneerClient; me: string }) {
  const queries = useQueryClient();
  const [editing, setEditing] = useState<Editing | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const versions = useQuery({
    queryKey: ["terms-versions"],
    queryFn: () => client.termsVersions(),
  });
  const drafts = useQuery({
    queryKey: ["terms-drafts"],
    queryFn: () => client.termsDrafts(),
  });
  const settled = (draft: TermsDraft) => {
    void queries.invalidateQueries({ queryKey: ["terms-drafts"] });
    void queries.invalidateQueries({ queryKey: ["terms-versions"] });
    setNotice(
      draft.decision
        ? `${draft.version.terms_id}: ${DECISION_LABEL[draft.decision]}을(를) 기록했습니다.`
        : `${draft.version.terms_id}: 개정 ${draft.revision}을(를) 저장했습니다.`,
    );
  };
  const write = useMutation({
    mutationFn: ({ draftId, version }: Editing) =>
      draftId ? client.reviseTermsDraft(draftId, version) : client.newTermsDraft(version),
    onSuccess: (draft) => {
      setEditing(null);
      settled(draft);
    },
    onError: (e) => setNotice(message(e)),
  });
  const decide = useMutation({
    mutationFn: ({ draft, decision }: { draft: TermsDraft; decision: "approved" | "withdrawn" }) =>
      client.decideTermsDraft(draft.draft_id, {
        revision: draft.revision,
        decision,
      }),
    onSuccess: settled,
    onError: (e) => setNotice(message(e)),
  });
  const statuses = versions.data ? termsStatuses(versions.data, koreaToday()) : new Map<string, TermsStatus>();
  const inEffect = (kind: ConsentTerms["kind"]) =>
    versions.data?.find((version) => version.kind === kind && statuses.get(version.terms_id) === "current");
  const draftNow = (draft: TermsDraft): [string, string][] => {
    const current = inEffect(draft.version.kind);
    return [
      ["초안", `${draft.version.title} · 개정 ${draft.revision}`],
      ["시행 중인 판", current ? `${current.title} (${current.effective_from}부터)` : "없음"],
    ];
  };
  const busy = write.isPending || decide.isPending;

  return (
    <section className="space-y-8">
      <div>
        <h1 className="text-xl font-semibold">약관</h1>
        <p className="mt-1 text-sm text-slate-500">
          직원이 초안을 쓰고 승인하면 시행일에 게시됩니다. 쓴 직원이 승인해도 됩니다. 게시된 판은 고칠 수 없으니
          바꾸려면 새 판 id 로 새 초안을 씁니다. 중대한 변경은 회원에게 다음 로그인 때 다시 묻습니다.
        </p>
        {notice && <p className="mt-3 rounded bg-slate-100 px-3 py-2 text-sm">{notice}</p>}
      </div>

      <div>
        <div className="flex items-center justify-between">
          <h2 className="font-semibold">초안</h2>
          <button
            type="button"
            className="rounded bg-slate-800 px-3 py-1 text-sm text-white disabled:opacity-50"
            disabled={busy}
            onClick={() => setEditing({ draftId: null, version: EMPTY })}
          >
            새 초안
          </button>
        </div>
        {editing && (
          <DraftForm
            editing={editing}
            busy={busy}
            onCancel={() => setEditing(null)}
            onSubmit={(version) => write.mutate({ draftId: editing.draftId, version })}
            onInvalid={setNotice}
          />
        )}
        {drafts.isPending && <p className="mt-4 text-slate-500">불러오는 중…</p>}
        {drafts.isError && <p className="mt-4 text-red-700">{message(drafts.error)}</p>}
        {drafts.data &&
          (drafts.data.length === 0 ? (
            <p className="mt-4 text-slate-500">초안이 없습니다.</p>
          ) : (
            <table className="mt-4 w-full rounded-lg bg-white text-sm shadow-sm">
              <thead className="text-left text-slate-500">
                <tr>
                  <th className="px-3 py-2">종류</th>
                  <th className="px-3 py-2">판</th>
                  <th className="px-3 py-2">시행일</th>
                  <th className="px-3 py-2">개정</th>
                  <th className="px-3 py-2">상태</th>
                  <th className="px-3 py-2" />
                </tr>
              </thead>
              <tbody>
                {drafts.data.map((draft) => (
                  <tr key={draft.draft_id} className="border-t border-slate-100 align-top">
                    <td className="px-3 py-2">{TERMS_KIND_LABEL[draft.version.kind]}</td>
                    <td className="px-3 py-2">
                      <details>
                        <summary className="cursor-pointer">{draft.version.title}</summary>
                        <p className="mt-1 font-mono text-xs text-slate-500">{draft.version.terms_id}</p>
                        <div className="mt-2 max-h-96 overflow-y-auto whitespace-pre-wrap text-slate-700">
                          {draft.version.body}
                        </div>
                      </details>
                    </td>
                    <td className="px-3 py-2">{draft.version.effective_from}</td>
                    <td className="px-3 py-2">
                      {draft.revision} · {draft.written_by === me ? "나" : draft.written_by}
                    </td>
                    <td className="px-3 py-2">
                      {draft.decision
                        ? `${DECISION_LABEL[draft.decision]} · ${draft.decided_by === me ? "나" : draft.decided_by}`
                        : "검토 대기"}
                    </td>
                    <td className="space-x-2 whitespace-nowrap px-3 py-2 text-right">
                      {draft.decision === null && (
                        <>
                          <button
                            type="button"
                            className="text-blue-700 hover:underline disabled:opacity-50"
                            disabled={busy}
                            onClick={() =>
                              setEditing({
                                draftId: draft.draft_id,
                                version: draft.version,
                              })
                            }
                          >
                            고치기
                          </button>
                          <ConfirmAction
                            label="승인"
                            title={`${TERMS_KIND_LABEL[draft.version.kind]} 승인`}
                            now={draftNow(draft)}
                            effects={[
                              draft.version.effective_from <= koreaToday()
                                ? "바로 시행됩니다."
                                : `${draft.version.effective_from} 에 시행됩니다. 그때까지는 지금 판이 그대로입니다.`,
                              draft.version.major
                                ? `중대한 변경이라 회원 ${draft.members?.toLocaleString("ko-KR") ?? "모두"}${draft.members === undefined ? "" : "명"}에게 시행일 뒤 다음 로그인 때 다시 묻습니다.`
                                : "중대한 변경이 아니라 이미 동의한 회원에게는 다시 묻지 않습니다.",
                              "승인한 판은 고치거나 거둘 수 없습니다. 바꾸려면 새 초안을 씁니다.",
                              <Changes key="changes" before={inEffect(draft.version.kind)} after={draft.version} />,
                            ]}
                            className="text-green-700 hover:underline disabled:opacity-50"
                            disabled={busy || !versions.data}
                            onConfirm={() => decide.mutate({ draft, decision: "approved" })}
                          />
                          <ConfirmAction
                            label="철회"
                            title={`${TERMS_KIND_LABEL[draft.version.kind]} 초안 철회`}
                            now={draftNow(draft)}
                            effects={[
                              "이 초안이 끝나고 되돌릴 수 없습니다. 다시 하려면 새 초안을 씁니다.",
                              "회원에게 보이는 판은 바뀌지 않습니다.",
                            ]}
                            className="text-red-700 hover:underline disabled:opacity-50"
                            disabled={busy}
                            onConfirm={() => decide.mutate({ draft, decision: "withdrawn" })}
                          />
                        </>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          ))}
      </div>

      <div>
        <h2 className="font-semibold">게시된 판</h2>
        {versions.isPending && <p className="mt-4 text-slate-500">불러오는 중…</p>}
        {versions.isError && <p className="mt-4 text-red-700">{message(versions.error)}</p>}
        {versions.data &&
          (versions.data.length === 0 ? (
            <p className="mt-4 text-slate-500">아직 게시한 판이 없습니다.</p>
          ) : (
            <table className="mt-4 w-full rounded-lg bg-white text-sm shadow-sm">
              <thead className="text-left text-slate-500">
                <tr>
                  <th className="px-3 py-2">종류</th>
                  <th className="px-3 py-2">제목</th>
                  <th className="px-3 py-2">시행일</th>
                  <th className="px-3 py-2">상태</th>
                  <th className="px-3 py-2">중대한 변경</th>
                  <th className="px-3 py-2">판 id</th>
                </tr>
              </thead>
              <tbody>
                {versions.data.map((version) => (
                  <tr key={version.terms_id} className="border-t border-slate-100 align-top">
                    <td className="px-3 py-2">{TERMS_KIND_LABEL[version.kind]}</td>
                    <td className="px-3 py-2">
                      <details>
                        <summary className="cursor-pointer">{version.title}</summary>
                        <div className="mt-2 max-h-96 overflow-y-auto whitespace-pre-wrap text-slate-700">
                          {version.body}
                        </div>
                      </details>
                    </td>
                    <td className="px-3 py-2">{version.effective_from}</td>
                    <td className="px-3 py-2">{TERMS_STATUS_LABEL[statuses.get(version.terms_id) ?? "past"]}</td>
                    <td className="px-3 py-2">{version.major ? "예(다시 동의)" : "아니요"}</td>
                    <td className="px-3 py-2 font-mono">{version.terms_id}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ))}
      </div>
    </section>
  );
}

/** The lines a draft adds and takes out against the version in effect. */
function Changes({ before, after }: { before: ConsentTerms | undefined; after: ConsentTerms }) {
  const { gone, added } = changedLines(before, after);
  return (
    <>
      {before
        ? `시행 중인 판과 견주어 ${gone.length}줄이 빠지고 ${added.length}줄이 새로 들어갑니다.`
        : `처음 내는 판입니다(${added.length}줄).`}
      {before && gone.length + added.length > 0 && (
        <div className="mt-1 max-h-60 overflow-y-auto rounded border border-slate-200 p-2 text-xs">
          {gone.length > 0 && (
            <del className="block whitespace-pre-wrap text-red-700">{gone.map((line) => `− ${line}`).join("\n")}</del>
          )}
          {added.length > 0 && (
            <ins className="block whitespace-pre-wrap text-green-800 no-underline">
              {added.map((line) => `+ ${line}`).join("\n")}
            </ins>
          )}
        </div>
      )}
    </>
  );
}

const FIELD = "mt-1 w-full rounded border border-slate-300 px-2 py-1";

/** A version's fields; recipients are edited as their JSON list. */
function DraftForm({
  editing,
  busy,
  onCancel,
  onSubmit,
  onInvalid,
}: {
  editing: Editing;
  busy: boolean;
  onCancel: () => void;
  onSubmit: (version: ConsentTerms) => void;
  onInvalid: (notice: string) => void;
}) {
  const [version, setVersion] = useState<ConsentTerms>(editing.version);
  const [recipients, setRecipients] = useState(JSON.stringify(editing.version.recipients, null, 2));
  const set = <K extends keyof ConsentTerms>(key: K, value: ConsentTerms[K]) =>
    setVersion((current) => ({ ...current, [key]: value }));
  const submit = () => {
    try {
      const parsed: unknown = JSON.parse(recipients);
      if (!Array.isArray(parsed)) throw new Error("not a list");
      onSubmit({
        ...version,
        recipients: parsed as ConsentTerms["recipients"],
      });
    } catch {
      onInvalid("받는 자는 JSON 목록이어야 합니다.");
    }
  };

  return (
    <form
      className="mt-4 grid grid-cols-2 gap-3 rounded-lg bg-white p-4 text-sm shadow-sm"
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      <p className="col-span-2 font-medium">{editing.draftId ? "초안 고치기(새 개정)" : "새 초안"}</p>
      <label>
        종류
        <select
          className={FIELD}
          value={version.kind}
          disabled={editing.draftId !== null}
          onChange={(event) => set("kind", event.target.value as ConsentTerms["kind"])}
        >
          {Object.entries(TERMS_KIND_LABEL).map(([kind, label]) => (
            <option key={kind} value={kind}>
              {label}
            </option>
          ))}
        </select>
      </label>
      <label>
        판 id
        <input
          className={`${FIELD} font-mono`}
          value={version.terms_id}
          required
          onChange={(event) => set("terms_id", event.target.value)}
        />
      </label>
      <label>
        제목
        <input
          className={FIELD}
          value={version.title}
          required
          onChange={(event) => set("title", event.target.value)}
        />
      </label>
      <label>
        시행일
        <input
          className={FIELD}
          type="date"
          value={version.effective_from}
          required
          onChange={(event) => set("effective_from", event.target.value)}
        />
      </label>
      <label className="col-span-2 flex items-center gap-2">
        <input type="checkbox" checked={version.major} onChange={(event) => set("major", event.target.checked)} />
        중대한 변경(회원에게 다시 묻기)
      </label>
      <label className="col-span-2">
        전문(Markdown)
        <textarea
          className={`${FIELD} h-72 font-mono`}
          value={version.body}
          required
          onChange={(event) => set("body", event.target.value)}
        />
      </label>
      <label>
        동의를 거부할 권리
        <textarea
          className={`${FIELD} h-20`}
          value={version.refusal_right}
          onChange={(event) => set("refusal_right", event.target.value)}
        />
      </label>
      <label>
        거부의 불이익
        <textarea
          className={`${FIELD} h-20`}
          value={version.refusal_consequence}
          onChange={(event) => set("refusal_consequence", event.target.value)}
        />
      </label>
      <label className="col-span-2">
        받는 자(JSON 목록, 마케팅 수신은 빈 목록)
        <textarea
          className={`${FIELD} h-32 font-mono`}
          value={recipients}
          onChange={(event) => setRecipients(event.target.value)}
        />
      </label>
      <div className="col-span-2 flex justify-end gap-2">
        <button type="button" className="rounded px-3 py-1" onClick={onCancel}>
          닫기
        </button>
        <button type="submit" className="rounded bg-slate-800 px-3 py-1 text-white disabled:opacity-50" disabled={busy}>
          저장
        </button>
      </div>
    </form>
  );
}
