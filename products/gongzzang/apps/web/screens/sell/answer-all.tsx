/** @jsxImportSource @perfectory/ui */
"use client";

import type { AllAnswered } from "@perfectory/platform/listing";
import { listingsStillOfferedMutation } from "@perfectory/platform/listing/query";
import type { Membership } from "@perfectory/platform/member";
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
import { Read } from "@perfectory/ui/read";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { refusalDetail } from "@/lib/api/not-done";
import { type MyListing, rereadListings } from "@/lib/listings/mutations";
import { ROUTES } from "@/lib/routes";
import { ReadPanel } from "../frame/read-panel";
import { useOffice } from "../me/use-business";
import { useWayOut } from "../me/way-out";
import { type InCharge, usePeople } from "./in-charge";
import { isOfAdvertised, useMissing } from "./missing";
import { isOf, Pick, useEveryListing, useLine } from "./pick";
import { isAsked } from "./standing";

const useWay = () => useWayOut(undefined, ROUTES.me.listings);

/** 사무소의 매물 여럿에 「아직 내놓고 계신가요?」를 한 번에 답해요. */
export function AnswerAll(): React.ReactElement {
  const t = useTranslations("sell.answerAll");
  return (
    <ReadPanel
      title={t("title")}
      way={useWay()}
      read={useOffice()}
      none={{ title: t("notOffice"), what: t("notOfficeWhat") }}
    >
      {(office) => <Asked of={office} />}
    </ReadPanel>
  );
}

function Asked({ of }: { readonly of: Membership }) {
  const t = useTranslations("sell.answerAll");
  const way = useWay();
  const { organization_id } = of.organization;
  const [people = Read.waiting] = usePeople([of]);
  const listings = useEveryListing(organization_id, isAsked);
  return (
    <ReadPanel title={t("title")} way={way} read={Read.all({ people, listings })}>
      {(read) => <Answering organization_id={organization_id} way={way} {...read} />}
    </ReadPanel>
  );
}

function Answering({
  organization_id,
  way,
  people,
  listings: asked,
}: {
  readonly organization_id: string;
  readonly way: ReturnType<typeof useWay>;
  readonly people: readonly InCharge[];
  readonly listings: readonly MyListing[];
}) {
  const t = useTranslations("sell.answerAll");
  const router = useRouter();
  const client = useQueryClient();
  // 누구의 묶음에도 없어 안 보이는 매물에 답하지는 않아요.
  const listings = asked.filter((held) => people.some(({ member_id }) => isOf(member_id)(held)));
  // 모두 골라진 채로 열려요. 팔린 것만 빼요.
  const [out, setOut] = useState<ReadonlySet<string>>(new Set());
  const [pressed, setPressed] = useState(false);
  const every = listings.map(({ listing }) => listing.listing_id);
  const ids = every.filter((id) => !out.has(id));
  const say = useMutation({
    ...listingsStillOfferedMutation(),
    onSuccess: async ({ answered, unfinished }) => {
      if (answered > 0) toast(t("done", { count: answered }));
      if (unfinished.length === 0) router.push(ROUTES.me.listings as Route);
      await rereadListings(client);
    },
  });
  if (say.data && say.data.unfinished.length > 0) {
    return <Unfinished of={say.data.unfinished} listings={asked} way={way} />;
  }
  const none = every.length === 0;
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
            <Button block size="l" type="submit" loading={say.isPending || say.isSuccess}>
              {t("yes")}
            </Button>
          )
        }
      >
        <Pick
          title={t("which")}
          lack={pressed && ids.length === 0 && t("whichLack")}
          none={t("none")}
          people={[...people].sort((a, b) => Number(b.me) - Number(a.me))}
          listings={listings}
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
  listings,
  way,
}: {
  readonly of: AllAnswered["unfinished"];
  readonly listings: readonly MyListing[];
  readonly way: ReturnType<typeof useWay>;
}) {
  const t = useTranslations("sell.answerAll");
  const lineOf = useLine();
  const missing = useMissing();
  const left = listings.flatMap((held) => {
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
