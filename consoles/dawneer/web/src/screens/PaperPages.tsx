/** @jsxImportSource @perfectory/ui */
import { Button, ConfirmDialog, Result, Stack, Text } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient, PageRegion, StaffDocument } from "../api/client";
import { documentRefusal, KIND_LABEL } from "../lib/documents";
import { Paper, PaperToMask } from "../parts/Paper";

/** A member's paper one page at a time, the last six digits of each resident registration number painted over, with a
 * numbered box where each field was read. Each link opens its page for five minutes. Staff paint over what the machine
 * left: only the painted pages are kept, and `onPainted` reads the paper again. */
export function PaperPages({
  client,
  document,
  onPainted,
}: {
  client: DawneerClient;
  document: StaffDocument;
  onPainted: () => void;
}) {
  const [boxes, setBoxes] = useState<PageRegion[] | null>(null);
  const [asking, setAsking] = useState(false);
  const [turned, setPage] = useState(1);
  const paint = useMutation({
    mutationFn: (drawn: PageRegion[]) => client.staffMaskDocument(document.document_id, drawn),
    onSuccess: () => {
      setAsking(false);
      setBoxes(null);
      onPainted();
    },
  });
  if (document.masking === "running")
    return <Result title="주민등록번호를 가리는 중입니다" description="잠시 뒤 다시 여세요." />;
  const count = document.pages.length;
  const page = Math.min(turned, count);
  const url = document.pages[page - 1];
  if (!url) return <Result title="열리지 않는 파일입니다" />;
  const waiting = document.masking === "waiting";
  const name = `${KIND_LABEL[document.kind]} ${page}쪽`;
  return (
    <Stack gap="12">
      {waiting && (
        <Text as="p" typography="body-small" color="warning">
          기계가 주민등록번호를 다 가렸는지 확신하지 못한 서류입니다. 직접 가려야 이 서류로 결정할 수 있습니다.
        </Text>
      )}
      {boxes ? (
        <PaperToMask
          key={url}
          url={url}
          name={name}
          page={page}
          boxes={boxes.filter((box) => box.page === page)}
          onDraw={(box) => setBoxes([...boxes, box])}
        />
      ) : (
        <Paper url={url} name={name} page={page} fields={document.fields} />
      )}
      {count > 1 && (
        <Stack row gap="8">
          <Button size="s" color="neutral" variant="weak" disabled={page === 1} onPress={() => setPage(page - 1)}>
            앞 쪽
          </Button>
          <div aria-live="polite">
            <Text typography="body-small">
              {page} / {count}쪽
            </Text>
          </div>
          <Button size="s" color="neutral" variant="weak" disabled={page === count} onPress={() => setPage(page + 1)}>
            다음 쪽
          </Button>
        </Stack>
      )}
      {boxes ? (
        <>
          <Text as="p" typography="body-small" color="secondary">
            {count > 1 && `${count}쪽을 모두 넘겨 보며 `}주민등록번호의 뒤 6자리마다 끌어서 상자를 그리세요. 자판으로는 그림에서 화살표로 상자를 옮기고, Shift와 화살표로 크기를 바꾸고, Enter로 놓습니다.
          </Text>
          <Stack row wrap gap="8">
            <Button size="s" disabled={boxes.length === 0 && !waiting} onPress={() => setAsking(true)}>
              {boxes.length === 0 ? "가릴 번호 없음" : `${boxes.length}곳 가려서 저장`}
            </Button>
            <Button size="s" color="neutral" variant="weak" disabled={boxes.length === 0} onPress={() => setBoxes(boxes.slice(0, -1))}>
              마지막 상자 지우기
            </Button>
            <Button size="s" color="neutral" variant="weak" onPress={() => setBoxes(null)}>
              그만두기
            </Button>
          </Stack>
          <ConfirmDialog
            open={asking}
            onClose={() => {
              setAsking(false);
              paint.reset();
            }}
            title={boxes.length === 0 ? "가릴 번호가 없나요?" : `${boxes.length}곳을 가릴까요?`}
            description="저장하면 가리기 전 그림은 지워지고, 되돌릴 수 없습니다."
            confirm="저장"
            danger
            loading={paint.isPending}
            error={paint.isError ? documentRefusal(paint.error) : undefined}
            onConfirm={() => paint.mutate(boxes)}
          />
        </>
      ) : (
        <Stack row>
          <Button size="s" {...(waiting ? {} : { color: "neutral", variant: "weak" })} onPress={() => setBoxes([])}>
            번호 가리기
          </Button>
        </Stack>
      )}
    </Stack>
  );
}
