"use client";

import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
  Field,
  NativeSelect,
  QueryState,
} from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { useRefusal } from "@/components/members/refused";
import {
  endMembership,
  fetchInvite,
  fetchOrganizationMembers,
  formatDay,
  inviteLink,
  type Membership,
  ORGANIZATIONS_QUERY_KEY,
  type OrganizationMember,
  organizationName,
  STAFF_ROLES,
  type StaffRole,
  setMemberRole,
} from "@/lib/members/organizations";

const TONE = { open: "done", paused: "waiting", closed: "refused" } as const;

/** 내 소속. 중개사무소의 대표에게는 초대 링크와 함께하는 사람도 보여요. */
export function MyMemberships({
  memberships,
}: {
  readonly memberships: readonly Membership[];
}): React.ReactElement | null {
  const t = useTranslations("organization.memberships");
  if (memberships.length === 0) return null;
  return (
    <section aria-labelledby="my-memberships">
      <h2 id="my-memberships" className="text-lg font-semibold text-ink">
        {t("title")}
      </h2>
      <ul className="mt-3 flex flex-col gap-6">
        {memberships.map((membership) => {
          const { organization, role, joined_at } = membership;
          return (
            <li key={organization.organization_id} className="flex flex-col gap-4 text-sm">
              <div className="flex flex-col gap-1 rounded-md border border-hairline p-4">
                <div className="flex items-center justify-between gap-3">
                  <h3 className="font-semibold text-ink">{organizationName(organization)}</h3>
                  <Badge variant={TONE[organization.standing]}>
                    {t(`standing.${organization.standing}`)}
                  </Badge>
                </div>
                <p className="text-body">
                  {t("since", {
                    role: t(`role.${organization.kind}.${role}`),
                    day: formatDay(joined_at),
                  })}
                </p>
                {organization.standing !== "open" && (
                  <p className="text-body">{t(`hidden.${organization.standing}`)}</p>
                )}
              </div>
              {organization.kind === "brokerage" && role === "representative" && (
                <>
                  <OfficeInvite organizationId={organization.organization_id} />
                  <OfficePeople organizationId={organization.organization_id} />
                </>
              )}
              <Leave membership={membership} />
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** 소속에서 나가기. 한 번 더 물어요. */
function Leave({ membership }: { readonly membership: Membership }): React.ReactElement {
  const { organization, member_id } = membership;
  const t = useTranslations(`organization.leave.${organization.kind}`);
  const tCancel = useTranslations("organization.leave");
  const refusal = useRefusal();
  const queryClient = useQueryClient();
  const leave = useMutation({
    mutationFn: () => endMembership(organization.organization_id, member_id),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ORGANIZATIONS_QUERY_KEY }),
  });
  return (
    <Dialog>
      <DialogTrigger asChild>
        <Button type="button" variant="link" className="self-start px-0">
          {t("ask")}
        </Button>
      </DialogTrigger>
      <DialogContent closeLabel={tCancel("cancel")}>
        <DialogTitle className="text-lg font-semibold">
          {t("title", { name: organizationName(organization) })}
        </DialogTitle>
        <DialogDescription className="text-sm text-muted">{t("what")}</DialogDescription>
        {leave.isError && (
          <p role="alert" className="text-sm text-error">
            {refusal(leave.error, tCancel("error"))}
          </p>
        )}
        <div className="flex justify-end gap-2">
          <DialogClose asChild>
            <Button type="button" variant="ghost">
              {tCancel("cancel")}
            </Button>
          </DialogClose>
          <Button
            type="button"
            variant="destructive"
            disabled={leave.isPending}
            onClick={() => leave.mutate()}
          >
            {tCancel("confirm")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

/** 사무소 초대 링크와 코드. 복사해 건네고, 새었다 싶으면 다시 만들어요(옛 링크는 바로 끝나요). */
function OfficeInvite({ organizationId }: { readonly organizationId: string }): React.ReactElement {
  const t = useTranslations("organization.invite");
  const queryClient = useQueryClient();
  const queryKey = [...ORGANIZATIONS_QUERY_KEY, organizationId, "invite"];
  const invite = useQuery({ queryKey, queryFn: () => fetchInvite(organizationId) });
  const remake = useMutation({
    mutationFn: () => fetchInvite(organizationId, true),
    onSuccess: (made) => queryClient.setQueryData(queryKey, made),
  });
  const [copied, setCopied] = useState(false);

  return (
    <section aria-label={t("title")} className="flex flex-col gap-2">
      <h3 className="text-base font-semibold text-ink">{t("title")}</h3>
      <QueryState read={invite} failed={t("loadFailed")} empty={null}>
        {({ code, expires_at }) => (
          <div className="flex flex-col gap-3 rounded-md border border-hairline p-4">
            <p className="text-body">{t("description")}</p>
            <p className="text-ink">
              {t.rich("code", {
                code: (chunks) => <strong className="font-mono">{chunks}</strong>,
                value: code,
                day: formatDay(expires_at),
              })}
            </p>
            <div className="grid grid-cols-2 gap-2">
              <Button
                type="button"
                onClick={() =>
                  navigator.clipboard.writeText(inviteLink(window.location.origin, code)).then(
                    () => setCopied(true),
                    () => setCopied(false),
                  )
                }
              >
                {t(copied ? "copied" : "copy")}
              </Button>
              <Button
                type="button"
                variant="secondary"
                disabled={remake.isPending}
                onClick={() => {
                  setCopied(false);
                  remake.mutate();
                }}
              >
                {t("remake")}
              </Button>
            </div>
            {remake.isError && (
              <p role="alert" className="text-error">
                {t("error")}
              </p>
            )}
          </div>
        )}
      </QueryState>
    </section>
  );
}

/** 함께하는 사람들: 본인인증한 이름이 있으면 이름으로, 없으면 가린 이메일로 알아봐요. */
function OfficePeople({ organizationId }: { readonly organizationId: string }): React.ReactElement {
  const t = useTranslations("organization.people");
  const people = useQuery({
    queryKey: [...ORGANIZATIONS_QUERY_KEY, organizationId, "people"],
    queryFn: () => fetchOrganizationMembers(organizationId),
    select: (all) => all.filter((person) => person.role !== "representative"),
  });

  return (
    <section aria-label={t("title")} className="flex flex-col gap-2">
      <h3 className="text-base font-semibold text-ink">{t("title")}</h3>
      <QueryState read={people} failed={t("loadFailed")} empty={t("empty")}>
        {(staff) => (
          <ul className="flex flex-col gap-2">
            {staff.map((person) => (
              <PersonRow
                key={person.member_id}
                organizationId={organizationId}
                person={person}
                name={person.name ?? person.contact_hint ?? t("unknown")}
              />
            ))}
          </ul>
        )}
      </QueryState>
    </section>
  );
}

/** 한 사람. "바꾸기"를 누르면 직위를 바꾸거나 내보내요. */
function PersonRow({
  organizationId,
  person,
  name,
}: {
  readonly organizationId: string;
  readonly person: OrganizationMember;
  readonly name: string;
}): React.ReactElement {
  const t = useTranslations("organization.people");
  const tRole = useTranslations("organization.memberships.role.brokerage");
  const refusal = useRefusal();
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);
  const change = useMutation({
    mutationFn: (role: StaffRole | null) =>
      role
        ? setMemberRole(organizationId, person.member_id, role)
        : endMembership(organizationId, person.member_id),
    onSuccess: () => {
      setOpen(false);
      return queryClient.invalidateQueries({
        queryKey: [...ORGANIZATIONS_QUERY_KEY, organizationId, "people"],
      });
    },
  });
  return (
    <li className="flex items-center justify-between gap-3 rounded-md border border-hairline px-4 py-3">
      <div className="flex min-w-0 flex-col gap-1">
        <span className="break-all text-ink">{name}</span>
        <span className="text-caption text-muted">
          {t("since", { role: tRole(person.role), day: formatDay(person.joined_at) })}
        </span>
      </div>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogTrigger asChild>
          <Button
            type="button"
            variant="link"
            className="px-0"
            aria-label={t("changeOf", { name })}
          >
            {t("change")}
          </Button>
        </DialogTrigger>
        <DialogContent closeLabel={t("cancel")}>
          <DialogTitle className="text-lg font-semibold">{name}</DialogTitle>
          <DialogDescription className="text-sm text-muted">{t("what")}</DialogDescription>
          <Field id={`role-${person.member_id}`} label={t("role")}>
            {(control) => (
              <NativeSelect
                {...control}
                value={person.role}
                disabled={change.isPending}
                onChange={(event) => change.mutate(event.target.value as StaffRole)}
              >
                {STAFF_ROLES.map((role) => (
                  <option key={role} value={role}>
                    {tRole(role)}
                  </option>
                ))}
              </NativeSelect>
            )}
          </Field>
          {change.isError && (
            <p role="alert" className="text-sm text-error">
              {refusal(change.error, t("error"))}
            </p>
          )}
          <Button
            type="button"
            variant="destructive"
            className="justify-self-start"
            disabled={change.isPending}
            onClick={() => change.mutate(null)}
          >
            {t("remove")}
          </Button>
        </DialogContent>
      </Dialog>
    </li>
  );
}
