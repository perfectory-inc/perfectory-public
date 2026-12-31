/** @jsxImportSource @perfectory/ui */
"use client";

import { Form, Panel, type PanelProps, PanelSection, type PanelSectionProps } from "@perfectory/ui";
import type { ReactNode } from "react";
import businessWords from "@/lib/i18n/messages/business.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { useWayOut } from "../me/way-out";

const useTranslations = translationsFrom(businessWords);

/** 어느 쪽 → 등록증 → 확인 → 누가. */
const STEPS = 4;

/** 인증의 한 걸음: 왼쪽에서 묻고, 오른쪽에 견줘 볼 것이 있어요. */
export function StepPanel({
  at,
  question,
  description,
  asset,
  aside,
  footer,
  note,
  errors,
  onSubmit,
  children,
}: {
  readonly at: 1 | 2 | 3 | 4;
  readonly question: string;
  readonly description?: string | undefined;
  readonly asset?: Extract<PanelSectionProps, { look: "question" }>["asset"];
  readonly aside?:
    | {
        readonly title: string;
        readonly children: ReactNode;
        /** 휴대폰에서 놓일 곳. */
        readonly narrow: NonNullable<PanelProps["aside"]>["narrow"];
      }
    | undefined;
  readonly footer?: ReactNode;
  readonly note?: ReactNode;
  readonly errors?: Record<string, string> | undefined;
  readonly onSubmit?: () => void;
  readonly children?: ReactNode;
}): React.ReactElement {
  const t = useTranslations("business");
  const wayOut = useWayOut(undefined, ROUTES.listings.index);
  return (
    <Form onSubmit={onSubmit ?? (() => {})} {...(errors && { errors })}>
      <Panel
        title={t("title")}
        {...wayOut}
        progress={{ at, of: STEPS }}
        footer={footer}
        note={note}
        {...(aside && {
          aside: {
            title: aside.title,
            narrow: aside.narrow,
            items: [{ id: "aside", children: aside.children }],
          },
        })}
      >
        <PanelSection
          look="question"
          title={question}
          description={description}
          {...(asset && { asset })}
        >
          {children}
        </PanelSection>
      </Panel>
    </Form>
  );
}
