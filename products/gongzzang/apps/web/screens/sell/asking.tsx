/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Alert,
  Form,
  Panel,
  PanelSection,
  Skeleton,
  Stack,
  Text,
  TextButton,
} from "@perfectory/ui";
import dynamic from "next/dynamic";
import { type ComponentProps, type ComponentType, type ReactNode, useState } from "react";
import sellWords from "@/lib/i18n/messages/sell.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { isUnread, lacksOf, type Step, wordedAs } from "@/lib/listings/answers";
import { type Asked, KindStep, OpenStep, PriceStep, ScopeStep, TextStep } from "./steps";
import type { Uploads } from "./uploads";
import type { Writing } from "./writing";

const useTranslations = translationsFrom(sellWords);

type Field = Asked & { readonly uploads: Uploads };

/** 물음의 코드를 받는 동안 그 자리에. */
const Coming = () => <Skeleton size="block" />;

/** 큰 물음은 거기까지 왔을 때 받아요. 첫 화면이 가벼워져요. */
const AddressStep = dynamic<Field>(
  () => import("./address-step").then((loaded) => loaded.AddressStep),
  { loading: Coming },
);
const PartStep = dynamic<Field>(() => import("./part-step").then((loaded) => loaded.PartStep), {
  loading: Coming,
});
const PhotoStep = dynamic<Field>(() => import("./photo-step").then((loaded) => loaded.PhotoStep), {
  loading: Coming,
});
const AdvertisedStep = dynamic<Field>(
  () => import("./advertised-step").then((loaded) => loaded.AdvertisedStep),
  { loading: Coming },
);
const FacilityStep = dynamic<Field>(
  () => import("./facility-step").then((loaded) => loaded.FacilityStep),
  { loading: Coming },
);

/** 대장을 읽어야 물을 수 있는 물음. */
export const needsRegister = (step: Step): boolean => step === "part" || step === "advertised";

/** 물음마다 적는 칸. 확인하는 물음에는 없어요. */
const FIELDS: Readonly<Partial<Record<Step, ComponentType<Field>>>> = {
  kind: KindStep,
  address: AddressStep,
  scope: ScopeStep,
  part: PartStep,
  price: PriceStep,
  advertised: AdvertisedStep,
  photo: PhotoStep,
  text: TextStep,
  open: OpenStep,
  facility: FacilityStep,
};

/** 물음 하나의 판. 올리기와 고치기가 같이 써요. */
export function Asking({
  step,
  writing,
  uploads,
  note,
  onSubmit,
  children,
  ...panel
}: Pick<
  Extract<ComponentProps<typeof Panel>, { children: ReactNode }>,
  "title" | "onBack" | "onClose" | "progress" | "footer" | "note" | "aside"
> & {
  readonly step: Step;
  readonly writing: Writing;
  readonly uploads: Uploads;
  readonly onSubmit: () => void;
  /** 확인하는 물음의 몸통. */
  readonly children?: ReactNode;
}): React.ReactElement {
  const t = useTranslations("sell");
  const { answers, change, register } = writing;
  const [pressed, setPressed] = useState<Step>();
  const deal = answers.deal_type ?? "sale";
  const title =
    step === "scope" || step === "part" || step === "price"
      ? t(`step.${step}.${deal}`)
      : t(`step.${wordedAs(step, answers)}`);
  const about = step === "advertised" ? `advertised.${answers.advertises}` : step;
  const { part } = lacksOf(answers);
  const lack = step === "part" ? part : undefined;
  const Fields = FIELDS[step];
  return (
    <Form
      onSubmit={() => {
        setPressed(step);
        // 어디를 고를지는 대장을 읽어야 알아요.
        if (!lack && !(needsRegister(step) && isUnread(answers))) onSubmit();
      }}
    >
      <Panel
        {...panel}
        note={
          register.failed && (needsRegister(step) || step === "check") ? (
            <Unread register={register} />
          ) : (
            note
          )
        }
      >
        <PanelSection
          key={step}
          look="question"
          title={title}
          description={wordOf(t, `about.${about}`)}
        >
          {lack && pressed === step && (
            <Text as="p" typography="body-small" color="danger" role="alert">
              {t(`lacks.${lack}`)}
            </Text>
          )}
          {Fields && <Fields answers={answers} change={change} uploads={uploads} />}
          {children}
        </PanelSection>
      </Panel>
    </Form>
  );
}

/** 건축물대장을 읽지 못했을 때: 다시 읽거나, 건물 이름 없이 이어 적어요. */
function Unread({ register }: { readonly register: Writing["register"] }) {
  const t = useTranslations("sell.register");
  return (
    <div role="alert">
      <Stack gap="8">
        <Alert color="red" icon="warning">
          {t("failed")}
        </Alert>
        <Stack row gap="16">
          <TextButton size="body-small" onPress={register.again}>
            {t("again")}
          </TextButton>
          <TextButton size="body-small" color="neutral" onPress={register.without}>
            {t("without")}
          </TextButton>
        </Stack>
      </Stack>
    </div>
  );
}
