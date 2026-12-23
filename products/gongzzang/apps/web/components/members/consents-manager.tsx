"use client";

import { QueryState } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { answerConsents, fetchConsents, givenKinds } from "@/lib/members/membership";

const CONSENTS_KEY = ["me", "consents"] as const;

/**
 * 동의 관리: 지금의 판마다 회원의 답. 가입의 필수 판은 탈퇴로만 끝나 끄지 못하고, 선택 판(마케팅·제3자 제공)은 언제든
 * 켜고 꺼요. 켜면 지금의 판에 동의, 끄면 지금의 판에서 철회로 남아요.
 */
export function ConsentsManager(): React.ReactElement {
  const t = useTranslations("membership.manage");
  const tTerms = useTranslations("membership.terms");
  const queryClient = useQueryClient();
  const consents = useQuery({ queryKey: CONSENTS_KEY, queryFn: fetchConsents });
  const answer = useMutation({
    mutationFn: (change: { terms_id: string; given: boolean }) => answerConsents([change]),
    onSettled: () => queryClient.invalidateQueries({ queryKey: CONSENTS_KEY }),
  });

  return (
    <div className="flex flex-col gap-3">
      <QueryState read={consents} failed={t("error")} empty={null}>
        {(answered) => {
          const given = givenKinds(answered.consents);
          const required = new Set(answered.required_kinds);
          return (
            <ul className="flex flex-col gap-3">
              {answered.terms.map((version) => (
                <li
                  key={version.terms_id}
                  className="rounded-md border border-hairline px-4 py-3 text-sm"
                >
                  {required.has(version.kind) ? (
                    <p className="flex items-center justify-between gap-2 text-ink">
                      <span className="font-medium">
                        {tTerms("required")} {version.title}
                      </span>
                      <span className="text-muted">{t("leaveOnly")}</span>
                    </p>
                  ) : (
                    <label className="flex items-center gap-2 text-ink">
                      <input
                        type="checkbox"
                        checked={given.has(version.kind)}
                        disabled={answer.isPending}
                        onChange={(event) =>
                          answer.mutate({ terms_id: version.terms_id, given: event.target.checked })
                        }
                      />
                      <span className="font-medium">
                        {tTerms("optional")} {version.title}
                      </span>
                    </label>
                  )}
                  <details className="mt-2">
                    <summary className="cursor-pointer text-muted">{tTerms("body")}</summary>
                    <div className="mt-2 max-h-64 overflow-y-auto whitespace-pre-wrap text-ink">
                      {version.body}
                    </div>
                  </details>
                </li>
              ))}
            </ul>
          );
        }}
      </QueryState>
      {answer.isError && (
        <p role="alert" className="text-sm text-error">
          {t("saveError")}
        </p>
      )}
    </div>
  );
}
