/** @jsxImportSource @perfectory/ui */
"use client";

import { invitedToOptions, joinMutation } from "@perfectory/platform/member/query";
import { Button, InfoList, Skeleton, Stack } from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { refusalOf } from "@/lib/api/refusal";
import { businessChanged } from "@/lib/data/business";
import { usePostPage } from "@/lib/http/post-page";
import businessRoleWords from "@/lib/i18n/messages/business-role.ko.json";
import gateLoginWords from "@/lib/i18n/messages/gate-login.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { API, ROUTES } from "@/lib/routes";
import { Inquiry } from "../inquiry";
import { Head, LookAround } from "./head";
import { withReturn } from "./login";
import { Failure } from "./pieces";

const useTranslations = translationsFrom(businessRoleWords, gateLoginWords);

/** 초대 링크를 열었지만 로그인하지 않았어요. 로그인하거나 가입하면 이 링크로 돌아와요. */
export function InviteOut({ code }: { readonly code: string }): React.ReactElement {
  const t = useTranslations("gate.invite");
  const router = useRouter();
  const { sending, post } = usePostPage();
  const returnTo = ROUTES.invite(code);
  return (
    <>
      <Head title={t("out.title")} description={t("out.what")} asset={{ icon: "person" }} />
      <Stack gap="8">
        <Button block size="l" loading={sending} onPress={() => post(API.auth.login, { returnTo })}>
          {t("out.logIn")}
        </Button>
        <Button
          block
          size="l"
          color="neutral"
          variant="weak"
          onPress={() => router.push(withReturn(ROUTES.loginJoin, returnTo) as Route)}
        >
          {t("out.join")}
        </Button>
      </Stack>
    </>
  );
}

/** 들어갈 수 없는 이유. 서비스의 말(`code`)이 어느 것인지 정해요. */
const STOPPED: Readonly<Record<string, "unknown" | "many" | "kind" | "shut">> = {
  unknown_invite: "unknown",
  too_many_failures: "many",
  in_other_kind: "kind",
  organization_not_open: "shut",
};

/** 부르는 사무소를 보여 주고, 본인인증한 이름으로 바로 들어가요. */
export function Invited({
  code,
  name,
}: {
  readonly code: string;
  /** 본인인증한 이름. */
  readonly name: string;
}): React.ReactElement {
  const t = useTranslations("gate.invite");
  const role = useTranslations("business.role.brokerage");
  const router = useRouter();
  const queryClient = useQueryClient();
  // 틀린 링크는 그 회원의 하루 실패로 세요: 한 번만 물어요.
  const invited = useQuery({
    ...invitedToOptions({ path: { code } }),
    retry: false,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const join = useMutation({
    ...joinMutation(),
    onSuccess: () => businessChanged(queryClient),
  });
  const toMine = (id?: string) => (
    <Button
      block
      size="l"
      onPress={() => router.push((id ? ROUTES.me.organization(id) : ROUTES.me.business) as Route)}
    >
      {t("mine")}
    </Button>
  );

  const stopped = STOPPED[String(refusalOf(join.error ?? invited.error).code)];
  if (stopped) {
    return (
      <>
        <Head
          title={t(`${stopped}.title`)}
          description={t(`${stopped}.what`)}
          asset={{ icon: "warning", color: "grey" }}
        />
        {stopped === "kind" && toMine()}
        <LookAround soft={stopped === "kind"} />
        {stopped === "many" && <Inquiry />}
      </>
    );
  }
  if (invited.isError) {
    return (
      <>
        <Head
          title={t("error.title")}
          description={t("error.what")}
          asset={{ icon: "warning", color: "grey" }}
        />
        <Button block size="l" loading={invited.isFetching} onPress={() => void invited.refetch()}>
          {t("error.again")}
        </Button>
      </>
    );
  }
  if (!invited.data) return <Skeleton size="block" />;
  const office = invited.data.name ?? t("noName");
  if (join.data) {
    return (
      <>
        <Head
          title={t("done.title", { office })}
          description={t("done.what", { role: role(join.data.role) })}
          asset={{ icon: "check" }}
        />
        {toMine(join.data.organization.organization_id)}
      </>
    );
  }
  return (
    <>
      <Head title={t("title", { office })} description={t("what")} asset={{ icon: "person" }} />
      <InfoList
        rows={[
          [t("name"), name],
          [t("role"), t("byList")],
        ]}
      />
      <Failure of={join.error} fallback={t("failed")} />
      <Stack gap="8">
        <Button
          block
          size="l"
          loading={join.isPending}
          onPress={() => join.mutate({ path: { code } })}
        >
          {t("submit")}
        </Button>
        <Button
          block
          size="l"
          color="neutral"
          variant="weak"
          onPress={() => router.push(ROUTES.listings.index as Route)}
        >
          {t("no")}
        </Button>
      </Stack>
    </>
  );
}
