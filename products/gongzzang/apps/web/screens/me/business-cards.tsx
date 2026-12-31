/** @jsxImportSource @perfectory/ui */
"use client";

import type { Claim, Organization } from "@perfectory/platform/member";
import {
  Badge,
  type BadgeColor,
  Button,
  Icon,
  PanelSection,
  PressCard,
  Result,
  Skeleton,
  Stack,
  Text,
} from "@perfectory/ui";
import type { Route } from "next";
import { usePathname, useRouter } from "next/navigation";
import { organizationName } from "@/lib/data/business";
import businessRoleWords from "@/lib/i18n/messages/business-role.ko.json";
import meWords from "@/lib/i18n/messages/me.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { ROUTES } from "@/lib/routes";
import { useMembership } from "../frame/member";
import { useBusiness } from "./use-business";

const useTranslations = translationsFrom(businessRoleWords, meWords);

const STANDING: Record<Organization["standing"], BadgeColor> = {
  open: "blue",
  paused: "yellow",
  closed: "red",
};
const CLAIM: Record<Claim["state"], BadgeColor> = {
  checking: "yellow",
  waiting: "yellow",
  joined: "blue",
  refused: "red",
};

/** 내 소속과 하던 인증. 아래에 단추가 없는 줄은 화살표가 갈 곳이 있다고 말해요. 둘 다 없으면 인증하러 가는 단추가 있고, 정지된 동안에는 그것도 없어요. */
export function BusinessCards(): React.ReactElement | null {
  const suspended = useMembership()?.state === "suspended";
  const { loading, failed, memberships, claims } = useBusiness();
  if (suspended && !loading && !failed && memberships.length + claims.length === 0) return null;
  return (
    <PanelSection>
      <Cards />
    </PanelSection>
  );
}

function Cards(): React.ReactElement {
  const t = useTranslations("me.card");
  const role = useTranslations("business.role");
  const path = usePathname();
  const router = useRouter();
  const { loading, failed, again, memberships, claims } = useBusiness();
  if (loading) {
    return (
      <Stack gap="4">
        <Skeleton />
        <Skeleton />
      </Stack>
    );
  }
  if (failed) {
    return (
      <Result
        failed
        title={t("failed")}
        action={
          <Button size="s" color="neutral" variant="weak" onPress={again}>
            {t("reload")}
          </Button>
        }
      />
    );
  }
  const verify = memberships.length > 0 ? ROUTES.me.anotherBusiness : ROUTES.me.business;
  if (memberships.length === 0 && claims.length === 0) {
    return (
      <PressCard
        flat
        label={t("none.title")}
        href={verify}
        foot={
          <Button block onPress={() => router.push(verify as Route)}>
            {t("none.go")}
          </Button>
        }
      >
        <Card title={t("none.title")} note={t("none.what")} badge={t("none.badge")} color="grey" />
      </PressCard>
    );
  }
  return (
    <Stack gap="24">
      {memberships.map(({ organization, role: mine }) => {
        const here = ROUTES.me.organization(organization.organization_id);
        const badge = t(`standing.${organization.standing}`);
        const name = organizationName(organization);
        return (
          <PressCard
            key={organization.organization_id}
            flat
            label={`${name}, ${badge}`}
            href={here}
            current={path === here || path.startsWith(`${here}/`)}
          >
            <Card
              title={name}
              note={wordOf(role, `${organization.kind}.${mine}`)}
              badge={badge}
              color={STANDING[organization.standing]}
              arrow
            />
          </PressCard>
        );
      })}
      {claims.map((claim) => {
        const badge = t(`claim.${claim.state}`);
        const name = claim.name ?? t(`kind.${claim.kind}`);
        return (
          <PressCard
            key={claim.claim_id}
            flat
            label={`${name}, ${badge}`}
            href={verify}
            foot={
              claim.state === "refused" && (
                <Button block onPress={() => router.push(verify as Route)}>
                  {t("again")}
                </Button>
              )
            }
          >
            <Card
              title={name}
              note={t(`note.${claim.state}`)}
              badge={badge}
              color={CLAIM[claim.state]}
              arrow={claim.state !== "refused"}
            />
          </PressCard>
        );
      })}
    </Stack>
  );
}

function Card({
  title,
  note,
  badge,
  color,
  arrow = false,
}: {
  readonly title: string;
  readonly note: string | undefined;
  readonly badge: string;
  readonly color: BadgeColor;
  readonly arrow?: boolean;
}): React.ReactElement {
  return (
    <Stack row between gap="12" align="start">
      <Stack grow>
        <Text typography="body" strong>
          {title}
        </Text>
        <Text typography="caption" color="tertiary">
          {note}
        </Text>
      </Stack>
      <Stack row gap="8" align="center">
        <Badge color={color}>{badge}</Badge>
        {arrow && (
          <Text color="tertiary">
            <Icon name="right" size={16} />
          </Text>
        )}
      </Stack>
    </Stack>
  );
}
