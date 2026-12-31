/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, Panel, PanelSection } from "@perfectory/ui";
import { LostReads } from "@perfectory/ui/read";
import { type ReactNode, useState } from "react";
import { AskingBoard } from "./asking-board";

/** 적다가 창을 닫은 것이 있으면 이어서 적을지 먼저 물어요. 이 창에서 적던 것은 묻지 않고 이어져요. */
export function Resume<Draft>({
  name,
  find,
  title,
  way,
  words,
  said,
  children,
}: {
  readonly name: string;
  readonly find: () => Draft | null;
  readonly title: string;
  readonly way: { readonly onBack?: () => void; readonly onClose?: () => void };
  readonly words: Readonly<Record<"title" | "what" | "go" | "new", string>>;
  /** 무엇을 적던 것인지. */
  readonly said: (left: Draft) => ReactNode;
  /** 물음들. 이어서 적으면 적던 것을 받아요. */
  readonly children: (left: Draft | undefined) => ReactNode;
}): ReactNode {
  const [left, setLeft] = useState(() => (sessionStorage.getItem(name) ? null : find()));
  const [start, setStart] = useState<Draft>();
  // 물음들은 제 자리를 스스로 정해서, 못 읽은 것을 말할 자리는 그 바깥에 있어요.
  if (!left) return <LostReads>{children(start)}</LostReads>;
  return (
    <AskingBoard onMap={false}>
      <Panel
        title={title}
        {...way}
        footer={
          <>
            <Button size="l" color="neutral" variant="weak" onPress={() => setLeft(null)}>
              {words.new}
            </Button>
            <Button
              block
              size="l"
              onPress={() => {
                setStart(() => left);
                setLeft(null);
              }}
            >
              {words.go}
            </Button>
          </>
        }
      >
        <PanelSection look="question" title={words.title} description={words.what}>
          {said(left)}
        </PanelSection>
      </Panel>
    </AskingBoard>
  );
}
