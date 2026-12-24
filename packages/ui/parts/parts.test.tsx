import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { type ReactElement, useState } from "react";
import { afterEach, expect, test, vi } from "vitest";
import {
  Accordion,
  Badge,
  Button,
  Card,
  Checkbox,
  Chip,
  ChipGroup,
  ConfirmDialog,
  DatePicker,
  Grid,
  I18nProvider,
  IconButton,
  InfoList,
  MapButton,
  MapButtons,
  MultilineTextField,
  Panel,
  PanelSection,
  Popover,
  PressCard,
  RangeSlider,
  Result,
  SearchField,
  SearchSuggest,
  SectionTabs,
  SegmentedControl,
  Select,
  SideNav,
  Skeleton,
  Stack,
  Table,
  Tabs,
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

const FOUND = [
  {
    title: "지역",
    items: [{ id: "a", icon: "locate" as const, label: "가람시", note: "매물 2개" }],
  },
  { title: "산업단지", items: [{ id: "b", icon: "factory" as const, label: "가람 산업단지" }] },
];
const STOPS = [0, 10, 20, 30];
const Search = ({
  onPick,
  groups = FOUND,
}: {
  onPick: (id: string) => void;
  groups?: typeof FOUND;
}) => {
  const [value, onChange] = useState("");
  return (
    <SearchSuggest label="지역" none="찾은 곳이 없어요" {...{ value, onChange, groups, onPick }} />
  );
};

const PARTS: Record<string, ReactElement> = {
  Accordion: (
    <Accordion
      items={[
        { id: "a", title: "등기부", summary: "소유자가 같습니다", open: true, children: "글" },
        { id: "b", title: "대장", summary: "위반이 없습니다", children: "글" },
      ]}
    />
  ),
  "InfoList 줄": <InfoList look="lines" rows={[["보증금", "2억"]]} />,
  MapButtons: (
    <MapButtons label="지도에 볼 것">
      <MapButton icon="layers" text="지적" label="지적도" on />
      <Popover title="실거래" trigger={<MapButton icon="list" label="실거래" />}>
        기간
      </Popover>
    </MapButtons>
  ),
  RangeSlider: (
    <RangeSlider label="값" stops={STOPS} value={{ min: 10 }} say={String} onChange={noop} />
  ),
  SearchSuggest: <Search onPick={noop} />,
  SectionTabs: (
    <Panel open title="공장">
      <SectionTabs label="묶음" items={[{ id: "deal", label: "거래" }]} />
      <PanelSection id="deal" title="거래 조건">
        글
      </PanelSection>
    </Panel>
  ),
  Tabs: (
    <Tabs
      label="실거래"
      value="a"
      onChange={noop}
      items={KINDS.map((kind) => ({ ...kind, children: kind.label }))}
    />
  ),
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
  ChipGroup: <ChipGroup label="종류" options={KINDS} value={["a"]} onChange={noop} />,
  IconButton: <IconButton icon="heart" label="관심" on />,
  "Panel 회색": (
    <Panel
      open
      title="매물"
      onClose={noop}
      cards={{
        title: "매물 2개",
        sort: { label: "정렬", value: "a", items: KINDS, onChange: noop },
        items: [
          { id: "1", label: "공장 매매", current: true, onPress: noop, children: "공장" },
          { id: "2", children: "숨겨진 매물" },
        ],
      }}
    />
  ),
  "Panel 흰색": (
    <Panel open title="공장 매매" onBack={noop} footer={<Button block>연락하기</Button>}>
      <PanelSection title="거래 조건">
        <PressCard
          flat
          label="매물 열기"
          href="#/1"
          side={<IconButton icon="heart" label="관심" />}
        >
          공장
        </PressCard>
      </PanelSection>
    </Panel>
  ),
  "Panel 기다림": <Panel open title="매물" cards={{ title: "매물", loading: true, items: [] }} />,
  Popover: (
    <Popover title="가격" trigger={<Chip on>10억까지</Chip>}>
      값
    </Popover>
  ),
  SideNav: (
    <SideNav
      label="메뉴"
      groups={[
        { title: "찾기", items: [{ icon: "map", label: "지도", href: "#/", current: true }] },
        { title: "내 것", items: [{ icon: "bell", label: "알림", href: "#/b", count: 120 }] },
        { title: "최근 본 매물", items: [{ label: "창고", note: "임대 100만", href: "#/c" }] },
      ]}
    />
  ),
  InfoList: <InfoList rows={[["상호", "보기공장"], ["업태", null], false]} />,
  Result: <Result title="없습니다" action={<Button>새로 만들기</Button>} />,
  SegmentedControl: <SegmentedControl label="볼 것" value="a" items={KINDS} onChange={noop} />,
  Select: <Select label="종류" none="모두" value={undefined} options={KINDS} onChange={noop} />,
  Checkbox: <Checkbox label="내 것만" checked onChange={noop} />,
  SearchField: <SearchField label="이름" value="가" onSearch={noop} />,
  Skeleton: <Skeleton />,
  Table: (
    <Table
      label="서류"
      columns={[{ title: "이름", rowHeader: true, cell: (row: string) => row }]}
      rows={["가"]}
      rowKey={(row) => row}
    />
  ),
  "Table 펼침": (
    <Table
      label="서류"
      columns={[{ title: "이름", rowHeader: true, cell: (row: string) => row }]}
      rows={["가"]}
      rowKey={(row) => row}
      opened={(row) => `${row}의 내용`}
    />
  ),
  "Table 옆에 열린 줄": (
    <Table
      label="서류"
      columns={[{ title: "이름", rowHeader: true, cell: (row: string) => row }]}
      rows={["가", "나"]}
      rowKey={(row) => row}
      current={(row) => row === "나"}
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

test("Checkbox 는 글을 눌러도 켜지고, 키보드로도 켜진다", async () => {
  const change = vi.fn();
  show(<Checkbox label="내 것만" checked={false} onChange={change} />);
  await userEvent.click(screen.getByText("내 것만"));
  expect(change).toHaveBeenLastCalledWith(true);
  await userEvent.keyboard(" ");
  expect(change).toHaveBeenCalledTimes(2);
});

test("SearchField 는 치는 동안에는 찾지 않고, Enter·칸 떠나기·지우기에 바뀐 말을 한 번 알린다", async () => {
  const search = vi.fn();
  const field = (value: string) => (
    <>
      <SearchField label="이름" value={value} onSearch={search} />
      <Button>밖</Button>
    </>
  );
  const { rerender } = show(field(""));
  await userEvent.type(screen.getByRole("searchbox", { name: "이름" }), " 가 ");
  expect(search).not.toHaveBeenCalled();
  await userEvent.keyboard("{Enter}");
  expect(search).toHaveBeenCalledExactlyOnceWith("가");
  rerender(field("가"));
  await userEvent.click(screen.getByRole("button", { name: "밖" }));
  expect(search).toHaveBeenCalledOnce();
  await userEvent.click(screen.getByRole("button", { name: "지우기" }));
  expect(search).toHaveBeenLastCalledWith("");
  expect(search).toHaveBeenCalledTimes(2);
});

test("SearchField 는 칸을 떠나면 적은 말로 찾는다", async () => {
  const search = vi.fn();
  show(
    <>
      <SearchField label="이름" value="" onSearch={search} />
      <Button>밖</Button>
    </>,
  );
  await userEvent.type(screen.getByRole("searchbox"), "나");
  await userEvent.click(screen.getByRole("button", { name: "밖" }));
  expect(search).toHaveBeenCalledExactlyOnceWith("나");
});

test("Table 은 펼친 줄 아래에만 내용을 두고, 여는 버튼은 펼쳤는지 말한다", () => {
  show(
    <Table
      label="서류"
      columns={[
        {
          title: "이름",
          cell: (row: string) => (
            <TextButton expanded={row === "나"} onPress={noop}>
              {row}
            </TextButton>
          ),
        },
      ]}
      rows={["가", "나"]}
      rowKey={(row) => row}
      opened={(row) => row === "나" && "나의 내용"}
    />,
  );
  expect(screen.getAllByRole("row")).toHaveLength(4);
  expect(screen.getByRole("button", { name: "나" }).getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByRole("button", { name: "가" }).getAttribute("aria-expanded")).toBe("false");
});

test("Esc 는 초점이 어디에 있든 맨 위에 열린 것 하나만 닫는다", async () => {
  const [list, detail] = [vi.fn(), vi.fn()];
  const panels = (open: boolean) => (
    <>
      <Panel open title="목록" onClose={list}>
        <Popover title="가격" trigger={<Chip>가격</Chip>}>
          값
        </Popover>
      </Panel>
      <Panel open={open} title="상세" onClose={detail}>
        글
      </Panel>
    </>
  );
  const { rerender } = show(panels(true));
  await userEvent.click(screen.getByRole("button", { name: "가격" }));
  (document.activeElement as HTMLElement).blur();
  await userEvent.keyboard("{Escape}");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(detail).not.toHaveBeenCalled();
  await userEvent.keyboard("{Escape}");
  expect(detail).toHaveBeenCalledOnce();
  rerender(<main>{panels(false)}</main>);
  await userEvent.keyboard("{Escape}");
  expect(list).toHaveBeenCalledOnce();
  expect(detail).toHaveBeenCalledOnce();
});

test("닫힌 Panel 은 사라지는 동안 마지막 내용을 보이고, 초점은 연 것으로 돌아간다", async () => {
  const page = (name?: string) => (
    <>
      <Button>열기</Button>
      <Panel open={name !== undefined} title={name} onClose={noop}>
        {name ? <Button>{name} 안</Button> : null}
      </Panel>
    </>
  );
  const { rerender } = show(page());
  screen.getByRole("button", { name: "열기" }).focus();
  rerender(<main>{page("공장")}</main>);
  screen.getByRole("button", { name: "공장 안" }).focus();
  rerender(<main>{page()}</main>);
  const leaving = screen.getByText("공장 안").closest("section") as HTMLElement;
  expect(leaving.inert).toBe(true);
  await Promise.resolve();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "열기" }));
  fireEvent.animationEnd(leaving);
  expect(screen.queryByText("공장 안")).toBeNull();
});

test("ChipGroup 은 고른 것을 options 의 차례로 알린다", async () => {
  const change = vi.fn();
  show(<ChipGroup label="종류" options={KINDS} value={["b"]} onChange={change} />);
  await userEvent.click(screen.getByRole("button", { name: "가" }));
  expect(change).toHaveBeenCalledExactlyOnceWith(["a", "b"]);
});

test("SearchSuggest 는 Enter 만 치면 맨 위의 것을, 화살표로 옮기면 그것을, 누르면 누른 것을 고르고 목록을 닫는다", async () => {
  const pick = vi.fn();
  show(<Search onPick={pick} />);
  const closed = () => waitFor(() => expect(screen.queryByRole("listbox")).toBeNull());
  await userEvent.keyboard("/");
  await userEvent.keyboard("가{Enter}");
  expect(pick).toHaveBeenLastCalledWith("a");
  await closed();
  await userEvent.click(screen.getByRole("combobox"));
  await userEvent.keyboard("{ArrowDown}{ArrowDown}{Enter}");
  expect(pick).toHaveBeenLastCalledWith("b");
  await closed();
  await userEvent.click(screen.getByRole("combobox"));
  await userEvent.click(screen.getByRole("option", { name: /가람시/ }));
  expect(pick).toHaveBeenLastCalledWith("a");
  await closed();
  expect(pick).toHaveBeenCalledTimes(3);
});

test("SearchSuggest 는 한글을 짓는 중의 Enter 로 고르지 않고, 없으면 없다고 말한다", async () => {
  const pick = vi.fn();
  const { unmount } = show(<Search onPick={pick} />);
  await userEvent.type(screen.getByRole("combobox"), "가");
  fireEvent.keyDown(screen.getByRole("combobox"), { key: "Enter", isComposing: true });
  expect(pick).not.toHaveBeenCalled();
  unmount();
  show(<Search onPick={pick} groups={[]} />);
  await userEvent.type(screen.getByRole("combobox"), "가{Enter}");
  expect(screen.getByText("찾은 곳이 없어요")).toBeTruthy();
  expect(pick).not.toHaveBeenCalled();
});

test("RangeSlider 는 끝까지 연 쪽을 빼고 알리고, 두 손잡이는 겹치지 않는다", async () => {
  const change = vi.fn();
  show(
    <RangeSlider
      label="값"
      stops={STOPS}
      value={{ min: 10, max: 20 }}
      say={(value) => `${value}억`}
      onChange={change}
    />,
  );
  const [least, most] = screen.getAllByRole("slider");
  expect(screen.getByRole("status").textContent).toBe("10억 ~ 20억");
  expect(least?.getAttribute("aria-valuetext")).toBe("10억");
  most?.focus();
  await userEvent.keyboard("{End}");
  expect(change).toHaveBeenLastCalledWith({ min: 10 });
  least?.focus();
  await userEvent.keyboard("{Home}");
  expect(change).toHaveBeenLastCalledWith({ max: 20 });
  await userEvent.keyboard("{ArrowRight}");
  expect(change).toHaveBeenLastCalledWith({ min: 10, max: 20 });
});
