/** @jsxImportSource @perfectory/ui */
"use client";

import type { AllAnswered } from "@perfectory/platform/listing";
import { listingsStillOfferedMutation } from "@perfectory/platform/listing/query";
import type { Organization } from "@perfectory/platform/member";
import {
  Alert,
  Button,
  Form,
  List,
  ListRow,
  Panel,
  PanelSection,
  Text,
  toast,
} from "@perfectory/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useState } from "react";
import { refusalDetail } from "@/lib/api/refusal";
import { colleaguesQuery } from "@/lib/data/business";
import sellMineWords from "@/lib/i18n/messages/sell-mine.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { MY_LISTINGS_KEY, newestListingKey } from "@/lib/listings/mutations";
import { ROUTES } from "@/lib/routes";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { useBusiness, useOffice } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { usePeople } from "./in-charge";
import { isOfAdvertised, useMissing } from "./missing";
import { isOf, Pick, useEveryListing, useLine } from "./pick";
import { isAsked } from "./standing";

const useTranslations = translationsFrom(sellMineWords);

const useWay = () => useWayOut(undefined, ROUTES.me.listings);

/** 사무소의 매물 여럿에 「아직 내놓고 계신가요?」를 한 번에 답해요. */
export function AnswerAll(): React.ReactElement {
  const t = useTranslations("sell.answerAll");
  const way = useWay();
  const business = useBusiness();
  const office = useOffice();
  const people = useQuery({
    ...colleaguesQuery(office?.organization_id ?? ""),
    enabled: office !== undefined,
  });
  if (!office) {
    const none = { title: t("notOffice"), what: t("notOfficeWhat") };
    return <WaitingPanel title={t("title")} way={way} read={business} none={none} />;
  }
  if (!people.data) return <WaitingPanel title={t("title")} way={way} read={waitOn(people)} />;
  return <Answering of={office} way={way} />;
}

function Answering({
  of,
  way,
}: {
  readonly of: Organization;
  readonly way: ReturnType<typeof useWay>;
}) {
  const t = useTranslations("sell.answerAll");
  const router = useRouter();
  const client = useQueryClient();
  const { organization_id } = of;
  const people = [...usePeople([of]).values()].sort((a, b) => Number(b.me) - Number(a.me));
  const read = useEveryListing(organization_id, "office", isAsked);
  // 누구의 묶음에도 없어 안 보이는 매물에 답하지는 않아요.
  const listings = read.listings.filter((held) =>
    people.some(({ member_id }) => isOf(member_id)(held)),
  );
  // 모두 골라진 채로 열려요. 팔린 것만 빼요.
  const [out, setOut] = useState<ReadonlySet<string>>(new Set());
  const [pressed, setPressed] = useState(false);
  const every = listings.map(({ listing }) => listing.listing_id);
  const ids = every.filter((id) => !out.has(id));
  const say = useMutation({
    ...listingsStillOfferedMutation(),
    onSuccess: async ({ answered, unfinished }, { body }) => {
      if (answered > 0) toast(t("done", { count: answered }));
      if (unfinished.length === 0) router.push(ROUTES.me.listings as Route);
      await Promise.all([
        client.invalidateQueries({ queryKey: MY_LISTINGS_KEY }),
        ...(body.listing_ids ?? []).map((id) =>
          client.invalidateQueries({ queryKey: newestListingKey(id) }),
        ),
      ]);
    },
  });
  if (say.data && say.data.unfinished.length > 0) {
    return <Unfinished of={say.data.unfinished} read={read} way={way} />;
  }
  const none = !read.reading && !read.failed && every.length === 0;
  return (
    <Form
      onSubmit={() => {
        setPressed(true);
        if (ids.length > 0) say.mutate({ path: { organization_id }, body: { listing_ids: ids } });
      }}
    >
      <Panel
        title={t("title")}
        {...way}
        note={
          say.isError && (
            <div role="alert">
              <Alert color="red" icon="warning">
                {refusalDetail(say.error, t("failed"))}
              </Alert>
            </div>
          )
        }
        footer={
          !none && (
            <Button
              block
              size="l"
              type="submit"
              loading={read.reading || say.isPending || say.isSuccess}
            >
              {t("yes")}
            </Button>
          )
        }
      >
        <Pick
          title={t("which")}
          lack={pressed && ids.length === 0 && t("whichLack")}
          none={t("none")}
          people={people}
          read={{ ...read, listings }}
          ids={new Set(ids)}
          onIds={(now) => setOut(new Set(every.filter((id) => !now.has(id))))}
        />
        {!none && (
          <PanelSection>
            <Text as="p" typography="caption" color="tertiary">
              {t("soldWhat")}
            </Text>
          </PanelSection>
        )}
      </Panel>
    </Form>
  );
}

/** 꼭 있어야 하는 것이 빠져 답을 받지 못한 매물들. 열어서 채워요. */
function Unfinished({
  of,
  read,
  way,
}: {
  readonly of: AllAnswered["unfinished"];
  readonly read: ReturnType<typeof useEveryListing>;
  readonly way: ReturnType<typeof useWay>;
}) {
  const t = useTranslations("sell.answerAll");
  const lineOf = useLine();
  const missing = useMissing();
  const left = read.listings.flatMap((held) => {
    const lacks = of.find(({ listing_id }) => listing_id === held.listing.listing_id);
    return lacks ? [{ held, lacks: lacks.violations }] : [];
  });
  return (
    <Panel title={t("title")} {...way}>
      <PanelSection
        look="question"
        title={t("unfinished", { count: of.length })}
        description={t("unfinishedWhat")}
        asset={{ icon: "warning", color: "red" }}
      >
        <List>
          {left.map(({ held, lacks }) => {
            const { what, where, price } = lineOf(held);
            const id = held.listing.listing_id;
            return (
              <ListRow
                key={id}
                icon="sell"
                title={`${what} ${where}`}
                note={`${price} · ${missing(lacks)}`}
                href={
                  lacks.some(isOfAdvertised)
                    ? ROUTES.me.listingEdit(id, "advertised")
                    : ROUTES.me.listing(id)
                }
              />
            );
          })}
        </List>
      </PanelSection>
    </Panel>
  );
}
