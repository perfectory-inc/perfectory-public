/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Alert,
  Button,
  Checkbox,
  Form,
  Panel,
  PanelSection,
  Stack,
  Stepper,
  TextButton,
  toast,
} from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useRef, useState } from "react";
import { PaperRefused, refusalDetail, refusalOf } from "@/lib/api/refusal";
import { uploadPaper } from "@/lib/data/business";
import organizationWords from "@/lib/i18n/messages/organization.ko.json";
import sellManageWords from "@/lib/i18n/messages/sell-manage.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { firstLacking, isSaid } from "@/lib/listings/answers";
import { actOnListing, editListing, type MyListing } from "@/lib/listings/mutations";
import { answersOf } from "@/lib/listings/schema";
import { ROUTES } from "@/lib/routes";
import { PaperUpload } from "../business/paper-upload";
import { NotSent, Statement } from "../business/person-step";
import { useWayOut } from "../me/way-out";
import { Named } from "./named";
import { isMoved } from "./not-saved";
import { Seen } from "./seen";
import { photosOf, useReread } from "./use-act";

const useTranslations = translationsFrom(organizationWords, sellManageWords);

type Kind = "title_deed" | "power_of_attorney" | "seal_certificate";
type Owner = Partial<Record<Exclude<Kind, "title_deed">, File | undefined>>;

/** 새 매물은 몇 초 뒤에 회원 서비스도 알아요: 그때까지 몇 번 더 물어요. */
const TRIES = 6;
const WAIT_MS = 2_000;

async function uploadTo(listing: string, kind: Kind, file: File): Promise<void> {
  const more = { listingId: listing, ...(kind !== "title_deed" && { stated: true }) };
  for (let tried = 1; ; tried++) {
    try {
      await uploadPaper(kind, file, more);
      return;
    } catch (error) {
      if (refusalOf(error).code !== "listing" || tried === TRIES) throw error;
      await new Promise((resolve) => setTimeout(resolve, WAIT_MS));
    }
  }
}

/** 직거래 매물의 소유 확인: 등기부와, 다른 소유자마다의 위임장과 인감증명서를 내고 검토를 요청해요. */
export function Papers({ held }: { readonly held: MyListing }): React.ReactElement {
  const t = useTranslations("sell.papers");
  const said = useTranslations("organization.paper");
  const router = useRouter();
  const { listing, state } = held;
  const { listing_id: id } = listing;
  const way = useWayOut(ROUTES.me.listing(id), ROUTES.me.listings);
  const reread = useReread(id);
  const answers = answersOf(listing, photosOf(held));
  const [deed, setDeed] = useState<File>();
  const [others, setOthers] = useState<readonly Owner[]>([]);
  const [stated, setStated] = useState(false);
  /** 이미 올린 서류. 다시 보낼 때 같은 파일을 또 올리지 않아요. */
  const sent = useRef(new WeakSet<File>());
  const upload = async (kind: Kind, file: File | undefined) => {
    if (!file || sent.current.has(file)) return;
    await uploadTo(id, kind, file);
    sent.current.add(file);
  };
  const papers = useMutation({
    mutationFn: async () => {
      await upload("title_deed", deed);
      for (const owner of others) {
        await upload("power_of_attorney", owner.power_of_attorney);
        await upload("seal_certificate", owner.seal_certificate);
      }
    },
  });
  const review = useMutation({
    mutationFn: async () => {
      if (!isSaid(answers)) throw new Error("unsaid");
      // 돌려보낸 판은 그대로 다시 보낼 수 없어, 같은 내용의 새 판으로 보내요.
      const again = state.revision !== "draft";
      const now = again ? (await editListing(listing, answers)).listing : listing;
      await actOnListing(now, { step: "submit" });
    },
    onSuccess: reread,
    onError: (error) => {
      if (!isMoved(error)) return;
      toast(t("moved"), { done: false });
      void reread();
    },
  });
  const go = (to: string) => () => router.push(to as Route);
  const waits = state.revision === "in_review";
  const steps = [
    { title: t("way.saved"), note: t("way.savedNote") },
    waits
      ? { title: t("way.sent"), note: t("way.sentNote") }
      : { title: t("way.deed"), note: t("way.deedNote") },
    waits
      ? { title: t("way.looking"), note: t("way.lookingNote") }
      : { title: t("way.look"), note: t("way.lookNote") },
    { title: t("way.out"), note: t(`way.${listing.visibility}`) },
  ];
  const aside = {
    title: t("where"),
    narrow: "below" as const,
    items: [
      { id: "way", children: <Stepper steps={steps} current={waits ? 2 : 1} /> },
      ...(isSaid(answers)
        ? [{ id: "seen", children: <Seen answers={answers} method="direct" /> }]
        : []),
    ],
  };
  if (waits) {
    return (
      <Panel
        title={t("sentTitle")}
        {...way}
        aside={aside}
        footer={
          <>
            <Button size="l" color="neutral" variant="weak" onPress={go(ROUTES.listings.new)}>
              {t("oneMore")}
            </Button>
            <Button block size="l" onPress={go(ROUTES.me.listings)}>
              {t("mine")}
            </Button>
          </>
        }
      >
        <PanelSection
          look="question"
          asset={{ icon: "check" }}
          title={t("sent")}
          description={t("sentWhat")}
        />
      </Panel>
    );
  }
  const lacking = firstLacking(answers);
  const later = (
    <Button size="l" color="neutral" variant="weak" onPress={go(ROUTES.me.listings)}>
      {t("later")}
    </Button>
  );
  if (lacking) {
    return (
      <Panel
        title={t("title")}
        {...way}
        footer={
          <>
            {later}
            <Button block size="l" onPress={go(ROUTES.me.listingEdit(id, lacking))}>
              {t("fill")}
            </Button>
          </>
        }
      >
        <PanelSection look="question" title={t("lacking")} description={t("lackingWhat")} />
      </Panel>
    );
  }
  const setOwner = (at: number, more: Owner) =>
    setOthers((now) => now.map((owner, index) => (index === at ? { ...owner, ...more } : owner)));
  return (
    <Form
      onSubmit={() => {
        review.reset();
        papers.mutate(undefined, { onSuccess: () => review.mutate() });
      }}
    >
      <Panel
        title={t("title")}
        {...way}
        aside={aside}
        note={
          papers.error
            ? !(papers.error instanceof PaperRefused) && (
                <NotSent of={papers.error} failed={said("notSent")} />
              )
            : review.error &&
              !isMoved(review.error) && (
                <div role="alert">
                  <Alert color="red" icon="warning">
                    {refusalDetail(review.error, t("failed"))}
                  </Alert>
                </div>
              )
        }
        footer={
          <>
            {later}
            <Button
              block
              size="l"
              type="submit"
              loading={papers.isPending || review.isPending || review.isSuccess}
            >
              {t("submit")}
            </Button>
          </>
        }
      >
        <PanelSection look="question" title={t("way.deed")} description={t("what")}>
          <Paper kind="title_deed" file={deed} error={papers.error} onPick={setDeed} />
          <Checkbox
            label={t("others")}
            help={t("othersHelp")}
            checked={others.length > 0}
            onChange={(more) => setOthers(more ? [{}] : [])}
          />
          {others.map((owner, at) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: 소유자는 차례가 이름이고, 중간에서 빠지지 않아요.
            <Named key={at} name={t("other", { n: at + 1 })}>
              {(["power_of_attorney", "seal_certificate"] as const).map((kind) => (
                <Paper
                  key={kind}
                  kind={kind}
                  file={owner[kind]}
                  error={papers.error}
                  onPick={(file) => setOwner(at, { [kind]: file })}
                />
              ))}
            </Named>
          ))}
          {others.length > 0 && (
            <Stack gap="16">
              <TextButton size="body-small" onPress={() => setOthers((now) => [...now, {}])}>
                {t("anotherOwner")}
              </TextButton>
              <Statement stated={stated} onChange={setStated} />
            </Stack>
          )}
        </PanelSection>
      </Panel>
    </Form>
  );
}

function Paper({
  kind,
  file,
  error,
  onPick,
}: {
  readonly kind: Kind;
  readonly file: File | undefined;
  readonly error: unknown;
  readonly onPick: (file: File | undefined) => void;
}) {
  const t = useTranslations(`sell.papers.${kind}`);
  return (
    <PaperUpload
      label={t("name")}
      help={t("help")}
      file={file}
      error={error}
      onPick={onPick}
      {...(!file && { check: t("check") })}
    />
  );
}
