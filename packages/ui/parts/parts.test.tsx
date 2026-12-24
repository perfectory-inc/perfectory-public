import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import type { ReactElement } from "react";
import { afterEach, expect, test, vi } from "vitest";
import {
  Badge,
  Button,
  Card,
  ConfirmDialog,
  DatePicker,
  Grid,
  I18nProvider,
  InfoList,
  MultilineTextField,
  Result,
  SegmentedControl,
  Select,
  Skeleton,
  Stack,
  Table,
  Text,
  TextButton,
  TextField,
} from "../index";

afterEach(cleanup);
const show = (part: ReactElement) =>
  render(<main>{part}</main>, {
    wrapper: ({ children }) => <I18nProvider locale="ko-KR">{children}</I18nProvider>,
  });
const noop = () => undefined;
const KINDS = [
  { value: "a", label: "가" },
  { value: "b", label: "나" },
];

const PARTS: Record<string, ReactElement> = {
  Badge: <Badge color="green">읽음</Badge>,
  Button: <Button>저장</Button>,
  "Button 기다림": <Button loading>저장</Button>,
  Stack·Grid·Card: (
    <Grid min="240">
      <Card>
        <Stack gap="8">글</Stack>
      </Card>
    </Grid>
  ),
  ConfirmDialog: (
    <ConfirmDialog
      open
      title="지울까요?"
      description="되돌릴 수 없습니다."
      confirm="지우기"
      danger
      onClose={noop}
      onConfirm={noop}
    />
  ),
  DatePicker: <DatePicker label="이 날부터" value="2026-12-25" onChange={noop} />,
  "ConfirmDialog 적을 것": (
    <ConfirmDialog
      open
      title="거절할까요?"
      confirm="거절"
      incomplete
      onClose={noop}
      onConfirm={noop}
    >
      <MultilineTextField label="이유" help="직원만 봅니다." required value="" onChange={noop} />
    </ConfirmDialog>
  ),
  InfoList: <InfoList rows={[["상호", "보기공장"], ["업태", null], false]} />,
  Result: <Result title="없습니다" action={<Button>새로 만들기</Button>} />,
  SegmentedControl: <SegmentedControl label="볼 것" value="a" items={KINDS} onChange={noop} />,
  Select: <Select label="종류" none="모두" value={undefined} options={KINDS} onChange={noop} />,
  Skeleton: <Skeleton />,
  Table: (
    <Table
      label="서류"
      columns={[{ title: "이름", rowHeader: true, cell: (row: string) => row }]}
      rows={["가"]}
      rowKey={(row) => row}
    />
  ),
  "Table 기다림": (
    <Table
      label="서류"
      columns={[{ title: "이름", cell: (row: string) => row }]}
      rows={undefined}
      rowKey={(row) => row}
    />
  ),
  Text: <Text typography="body">글</Text>,
  TextButton: <TextButton href="#/a">열기</TextButton>,
  TextField: <TextField label="번호" help="숫자 열 자리" value="" onChange={noop} />,
};
test.each(Object.entries(PARTS))("%s 는 접근성 검사를 지난다", async (_, part) => {
  show(part);
  // 색 대비는 토큰 시험이, 쪽 전체의 규칙은 화면이 본다.
  const { violations } = await axe.run(
    { include: [document.body], exclude: ["[hidden]"] },
    { rules: { "color-contrast": { enabled: false }, region: { enabled: false } } },
  );
  expect(violations.map(({ id, nodes }) => `${id}: ${nodes[0]?.html}`)).toEqual([]);
});

test("기다리는 버튼은 눌리지 않고 이름을 지킨다", async () => {
  const press = vi.fn();
  show(
    <Button loading onPress={press}>
      저장
    </Button>,
  );
  await userEvent.click(screen.getByRole("button", { name: /저장/ }));
  expect(press).not.toHaveBeenCalled();
});

test("SegmentedControl 은 켜진 것을 다시 눌러도 끄지 않고, 다른 것을 누르면 알린다", async () => {
  const change = vi.fn();
  show(<SegmentedControl label="볼 것" value="a" items={KINDS} onChange={change} />);
  await userEvent.click(screen.getByRole("radio", { name: "가" }));
  expect(change).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("radio", { name: "나" }));
  expect(change).toHaveBeenCalledExactlyOnceWith("b");
});

test("Select 는 고른 값을, 「모두」면 undefined 를 알린다", async () => {
  const change = vi.fn();
  show(<Select label="종류" none="모두" value="a" options={KINDS} onChange={change} />);
  for (const [name, value] of [
    ["나", "b"],
    ["모두", undefined],
  ] as const) {
    await userEvent.click(screen.getByRole("button", { name: /종류/ }));
    await userEvent.click(screen.getByRole("option", { name }));
    expect(change).toHaveBeenLastCalledWith(value);
  }
});

test("DatePicker 는 치는 동안에는 알리지 않고 칸을 떠날 때 한 번 알린다", async () => {
  const change = vi.fn();
  show(
    <>
      <DatePicker label="이 날부터" value="2026-12-25" onChange={change} />
      <Button>밖</Button>
    </>,
  );
  await userEvent.click(screen.getByRole("spinbutton", { name: /^일/ }));
  await userEvent.keyboard("{ArrowDown}{ArrowDown}");
  expect(change).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "밖" }));
  expect(change).toHaveBeenCalledExactlyOnceWith("2026-12-23");
});

test("DatePicker 는 달력에서 고르면 바로 알리고, 지우면 undefined 를 알린다", async () => {
  const change = vi.fn();
  show(<DatePicker label="이 날부터" value="2026-12-25" onChange={change} />);
  const open = () => userEvent.click(screen.getByRole("button", { name: /이 날부터/ }));
  await open();
  await userEvent.click(screen.getByRole("button", { name: /12월 10일/ }));
  expect(change).toHaveBeenLastCalledWith("2026-12-10");
  await open();
  await userEvent.click(screen.getByRole("button", { name: "날짜 지우기" }));
  expect(change).toHaveBeenLastCalledWith(undefined);
});

test("ConfirmDialog 는 적을 것이 남았으면 할 일을 누르지 못하고, 취소는 된다", async () => {
  const [confirm, close] = [vi.fn(), vi.fn()];
  show(
    <ConfirmDialog
      open
      title="거절할까요?"
      confirm="거절"
      incomplete
      onClose={close}
      onConfirm={confirm}
    >
      <MultilineTextField label="이유" value="" onChange={noop} />
    </ConfirmDialog>,
  );
  await userEvent.click(screen.getByRole("button", { name: "거절" }));
  expect(confirm).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "취소" }));
  expect(close).toHaveBeenCalledOnce();
});

test("InfoList 는 빈 값을 「없음」으로 적고, 줄 자리가 비면 그 줄을 빼놓는다", () => {
  show(<InfoList rows={[["업태", null], false]} />);
  expect(screen.getByRole("term").textContent).toBe("업태");
  expect(screen.getByRole("definition").textContent).toBe("없음");
});

test("ConfirmDialog 는 하는 중에는 Escape 로 닫히지 않는다", async () => {
  const close = vi.fn();
  const dialog = (loading: boolean) => (
    <ConfirmDialog
      open
      title="지울까요?"
      description="되돌릴 수 없습니다."
      confirm="지우기"
      loading={loading}
      onClose={close}
      onConfirm={noop}
    />
  );
  const { rerender } = show(dialog(true));
  await userEvent.keyboard("{Escape}");
  expect(close).not.toHaveBeenCalled();
  rerender(dialog(false));
  await userEvent.keyboard("{Escape}");
  expect(close).toHaveBeenCalledOnce();
});
