import { readFileSync } from "node:fs";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import {
  Activity,
  createRef,
  type ReactElement,
  type ReactNode,
  useLayoutEffect,
  useState,
} from "react";
import { renderToString } from "react-dom/server";
import { afterEach, expect, test, vi } from "vitest";
import {
  Accordion,
  Alert,
  AmountField,
  AnimatePresence,
  Badge,
  BottomSheet,
  Button,
  Card,
  type ChatBubble,
  ChatBubbles,
  type ChatBubblesProps,
  Checkbox,
  Chip,
  ChipGroup,
  ConfirmDialog,
  DatePicker,
  Dialog,
  Divider,
  ErrorNumber,
  FileUpload,
  Form,
  Grid,
  I18nProvider,
  IconButton,
  InfoList,
  LineChart,
  type LineChartProps,
  List,
  ListRow,
  MapButton,
  MapButtons,
  Menu,
  MultilineTextField,
  Panel,
  PanelName,
  PanelSection,
  PhotoUpload,
  Popover,
  PressCard,
  RadioCards,
  RangeSlider,
  Result,
  SearchField,
  SearchSuggest,
  SectionTabs,
  SegmentedControl,
  Select,
  SideNav,
  Skeleton,
  SkipToPage,
  Stack,
  Stepper,
  Switch,
  TabBar,
  Table,
  Tabs,
  Text,
  TextButton,
  TextField,
  Toasts,
  Tooltip,
  toast,
} from "../index";
import { NARROW } from "./useNarrow";

afterEach(cleanup);
const show = (part: ReactElement) =>
  render(<main>{part}</main>, {
    wrapper: ({ children }) => <I18nProvider locale="ko-KR">{children}</I18nProvider>,
  });
const noop = () => undefined;
/** 휴대폰의 폭에서 한다. */
const onPhone = async (act: () => void | Promise<void>) => {
  const wide = window.matchMedia;
  window.matchMedia = (query) =>
    Object.assign(new EventTarget(), { matches: query === NARROW }) as MediaQueryList;
  try {
    await act();
  } finally {
    window.matchMedia = wide;
  }
};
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
const YEARS = [
  { at: 2095, value: 40 },
  { at: 2096, value: 60 },
  { at: 2098, value: 80 },
  { at: 2099, value: 100 },
];
const Yearly = ({ onPick }: Pick<LineChartProps, "onPick">) => (
  <LineChart
    label="해마다 가운데 값"
    from={2095}
    to={2099}
    line={{ name: "가운데 값", of: YEARS }}
    beside={{ name: "공시지가", of: [{ at: 2099, value: 30 }] }}
    dots={{ name: "이 땅의 거래", of: [{ at: 2097, value: 50 }] }}
    bars={{ name: "거래 수", of: [...YEARS, { at: 2097, value: 3 }] }}
    picked={undefined}
    onPick={onPick}
    say={(at) => `${at}년`}
    tick={String}
  />
);
const Search = ({
  onPick,
  groups = FOUND,
  loading = false,
}: {
  onPick: (id: string) => void;
  groups?: typeof FOUND;
  loading?: boolean;
}) => {
  const [value, onChange] = useState("");
  return (
    <SearchSuggest
      label="지역"
      none="찾은 곳이 없어요"
      {...{ value, onChange, groups, onPick, loading }}
    />
  );
};

const Sheet = (props: { onStop?: (at: number) => void; onClose?: () => void }) => {
  const [at, setAt] = useState(0);
  const stop = (next: number) => {
    props.onStop?.(next);
    setAt(next);
  };
  return (
    <BottomSheet open stops={[236, "52%"]} at={at} {...props} onStop={stop}>
      <Panel open title="목록">
        <TextField label="이름" value="" onChange={noop} />
      </Panel>
    </BottomSheet>
  );
};

const PARTS: Record<string, ReactElement> = {
  ChatBubbles: (
    <ChatBubbles
      who="느티나무"
      about="공장 매매"
      earlier={{ onLoad: noop, failed: true }}
      onResend={noop}
      items={[
        { id: "a", text: "네", when: "오전 10:20", day: "오늘" },
        { id: "b", text: "정문에서 봬요", when: "오전 10:21", mine: true, state: "failed" },
      ]}
    />
  ),
  "MultilineTextField 보내는 칸": (
    <MultilineTextField label="보낼 글" value="" onChange={noop} onSend={noop} />
  ),
  BottomSheet: <Sheet />,
  TabBar: (
    <TabBar
      label="메뉴"
      items={[
        { href: "#/", icon: "search", label: "찾기", current: true },
        { href: "#/chat", icon: "chat", label: "연락", count: 2 },
      ]}
    />
  ),
  Accordion: (
    <Accordion
      items={[
        { id: "a", title: "등기부", summary: "소유자가 같습니다", open: true, children: "글" },
        { id: "b", title: "대장", summary: "위반이 없습니다", children: "글" },
      ]}
    />
  ),
  Alert: (
    <Alert color="red" icon="warning" title="고칠 곳이 있어요">
      가격을 맞춰 주세요.
    </Alert>
  ),
  AmountField: (
    <AmountField label="매매가" value={3850000000} say={() => "38억 5,000만원"} onChange={noop} />
  ),
  Dialog: (
    <Dialog open title="약관" onClose={noop} footer={<Button onPress={noop}>동의하기</Button>}>
      글
    </Dialog>
  ),
  FileUpload·PhotoUpload: (
    <>
      <FileUpload label="등기부등본" help="PDF 나 사진" done="등기부.pdf" onPick={noop} />
      <PhotoUpload
        photos={[
          { id: "a", src: "data:," },
          { id: "b", src: "data:,", loading: true },
        ]}
        onAdd={noop}
        onMove={noop}
        onRemove={noop}
      />
    </>
  ),
  List: (
    <List>
      <ListRow
        name="가격"
        title="38억"
        mark={{ label: "고쳐 주세요", color: "red" }}
        onPress={noop}
      />
      <ListRow icon="bell" title="매물이 공개됐어요" note="한울리" side="어제" fresh href="#/a" />
      <ListRow name="사진" title="없음" empty current />
    </List>
  ),
  Menu: (
    <Menu
      label="사진"
      trigger={<Button opens>열기</Button>}
      items={[{ label: "빼기", onPress: noop }]}
    />
  ),
  "Panel 넓은 판과 물음": (
    <Panel
      open
      title="매물 올리기"
      progress={{ at: 3, of: 8 }}
      aside={{ title: "지금까지 적은 것", items: [{ id: "a", children: "공장" }], narrow: "none" }}
      ask={{
        title: "내릴까요?",
        description: "바로 안 보여요.",
        onClose: noop,
        children: (
          <Button onPress={noop} block>
            내리기
          </Button>
        ),
      }}
    >
      <PanelSection>글</PanelSection>
    </Panel>
  ),
  "Panel 글자 탭": (
    <Panel
      open
      title="내 매물"
      cards={{
        tabs: { label: "상태", value: "a", items: KINDS, onChange: noop },
        items: [
          {
            id: "1",
            label: "창고",
            onPress: noop,
            foot: <Button onPress={noop}>고칠 곳 보기</Button>,
            children: "창고",
          },
        ],
      }}
    />
  ),
  "Panel 물음": (
    <Panel title="사업자 인증" note="수수료는 없어요">
      <PanelSection
        look="question"
        title="개업일이 등록증과 달라요"
        description="등록증을 보고 고쳐 주세요."
        asset={{ icon: "warning", color: "red" }}
      >
        <InfoList
          look="cells"
          rows={[
            ["토지", "3,000㎡"],
            ["건물", "1,800㎡"],
            ["층고", null],
          ]}
        />
        <List look="cards">
          <ListRow
            icon="person"
            title="중개 맡기기"
            note="저희가 찾아요"
            point="사는 분만 내요"
            onPress={noop}
          />
        </List>
        <Divider>또는</Divider>
        <List look="plain">
          <ListRow icon="camera" title="사진" note="한 장이면 돼요" />
        </List>
        <Stack row align="start" gap="12">
          <Stack grow gap="4">
            <Text typography="caption">
              <Divider items={["공장", false, "가람 산업단지"]} />
            </Text>
            <Text oneLine>대로변 제조 공장</Text>
          </Stack>
          <Badge>새 글</Badge>
        </Stack>
      </PanelSection>
    </Panel>
  ),
  RadioCards: (
    <RadioCards label="종류" items={KINDS} value="a" check="골라 주세요." onChange={noop} />
  ),
  Stepper: <Stepper steps={[{ title: "검토" }, { title: "공개", note: "하루 안" }]} current={1} />,
  Switch: <Switch label="새 매물 알림" help="하루에 한 번" on onChange={noop} />,
  Tooltip: (
    <Tooltip text="공유">
      <IconButton onPress={noop} icon="share" label="공유" />
    </Tooltip>
  ),
  "InfoList 줄": <InfoList look="lines" rows={[["보증금", "2억"]]} />,
  MapButtons: (
    <MapButtons label="지도에 볼 것">
      <MapButton onPress={noop} icon="layers" text="지적" label="지적도" on />
      <Popover title="실거래" trigger={<MapButton opens icon="list" label="실거래" />}>
        기간
      </Popover>
    </MapButtons>
  ),
  LineChart: <Yearly onPick={noop} />,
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
  Button: <Button onPress={noop}>저장</Button>,
  "Button 기다림": (
    <Button onPress={noop} loading>
      저장
    </Button>
  ),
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
    <ConfirmDialog open title="거절할까요?" confirm="거절" onClose={noop} onConfirm={noop}>
      <MultilineTextField label="이유" help="직원만 봅니다." required value="" onChange={noop} />
    </ConfirmDialog>
  ),
  ChipGroup: <ChipGroup label="종류" options={KINDS} value={["a"]} onChange={noop} />,
  IconButton: <IconButton onPress={noop} icon="heart" label="관심" on />,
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
    <Panel
      open
      title="공장 매매"
      onBack={noop}
      footer={
        <Button onPress={noop} block>
          연락하기
        </Button>
      }
    >
      <PanelSection title="거래 조건">
        <PressCard
          flat
          label="매물 열기"
          href="#/1"
          side={<IconButton onPress={noop} icon="heart" label="관심" />}
        >
          공장
        </PressCard>
        <PressCard lined label="직접 연락하기" href="#/2">
          직접 연락하기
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
  Result: <Result title="없습니다" action={<Button onPress={noop}>새로 만들기</Button>} />,
  SegmentedControl: <SegmentedControl label="볼 것" value="a" items={KINDS} onChange={noop} />,
  Select: <Select label="종류" none="모두" value={undefined} options={KINDS} onChange={noop} />,
  Checkbox: <Checkbox label="내 것만" checked onChange={noop} />,
  SearchField: <SearchField label="이름" value="가" onSearch={noop} />,
  Skeleton: <Skeleton />,
  SkipToPage: <SkipToPage page={{ current: null }} />,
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
      <Button onPress={noop}>밖</Button>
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

test("DatePicker 는 고른 날의 요일을 말하고, 달력에서 앞의 날은 고르지 못한다", async () => {
  const change = vi.fn();
  show(<DatePicker weekday label="날짜" min="2026-12-26" value="2026-12-29" onChange={change} />);
  expect(screen.getByText("화요일")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: /날짜/ }));
  await userEvent.click(screen.getByRole("button", { name: /12월 25일/ }));
  expect(change).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: /12월 26일/ }));
  expect(change).toHaveBeenLastCalledWith("2026-12-26");
});

test("ConfirmDialog 는 빠진 것이 있으면 그 칸으로 가서 말하고, 적으면 부른다", async () => {
  const confirm = vi.fn();
  function Ask() {
    const [why, setWhy] = useState("");
    return (
      <ConfirmDialog open title="거절할까요?" confirm="거절" onClose={noop} onConfirm={confirm}>
        <TextField label="이유" required value={why} onChange={setWhy} />
      </ConfirmDialog>
    );
  }
  show(<Ask />);
  await userEvent.click(screen.getByRole("button", { name: "거절" }));
  expect(confirm).not.toHaveBeenCalled();
  const why = screen.getByRole("textbox", { name: "이유" });
  expect(document.activeElement).toBe(why);
  expect(screen.getByText("이유를 적어 주세요.")).toBeTruthy();
  await userEvent.type(why, "다른 서류{Enter}");
  expect(confirm).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "거절" }));
  expect(confirm).toHaveBeenCalledOnce();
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
      <Button onPress={noop}>밖</Button>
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

test("SearchField 는 적기 시작하면 흐린 이름을 감춘다", async () => {
  show(<SearchField label="이름" value="" onSearch={noop} />);
  const label = screen.getByText("이름");
  expect(label.className).toContain("is-empty");
  await userEvent.type(screen.getByRole("searchbox", { name: "이름" }), "나");
  expect(label.className).not.toContain("is-empty");
});

test("SearchField 는 칸을 떠나면 적은 말로 찾는다", async () => {
  const search = vi.fn();
  show(
    <>
      <SearchField label="이름" value="" onSearch={search} />
      <Button onPress={noop}>밖</Button>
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
      <Button onPress={noop}>열기</Button>
      <Panel open={name !== undefined} title={name} onClose={noop}>
        {name ? <Button onPress={noop}>{name} 안</Button> : null}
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

test.each([
  ["찾고 있어요", true],
  ["찾은 곳이 없어요", false],
])("SearchSuggest 의 「%s」는 고르는 줄이 아니고, 눌러도 그대로 있다", async (says, loading) => {
  const { rerender } = show(<Search onPick={noop} groups={[]} loading={loading} />);
  await userEvent.type(screen.getByRole("combobox"), "가");
  expect(screen.queryByRole("option")).toBeNull();
  await userEvent.click(screen.getByText(says));
  expect(screen.getByRole("status").textContent).toBe(says);
  expect(document.activeElement).toBe(screen.getByRole("combobox"));
  rerender(
    <main>
      <Search onPick={noop} />
    </main>,
  );
  expect(screen.getAllByRole("option")).not.toHaveLength(0);
  expect(screen.queryByRole("status")).toBeNull();
});

test("LineChart 는 화살표 키로 한 해씩 옮기고, 빈 해에서 선을 끊고, 손끝에 가까운 점을 고른다", () => {
  const pick = vi.fn();
  const { container } = show(<Yearly onPick={pick} />);
  const years = screen.getByRole("slider", { name: "해마다 가운데 값" });
  expect(years.getAttribute("aria-valuetext")).toBe("2099년");
  fireEvent.change(years, { target: { value: "1" } });
  expect(pick).toHaveBeenLastCalledWith({ at: 2096 });
  // 2097년은 거래 수만 있다: 고를 수는 있고, 선은 2095~2096 과 2098~2099 로 끊긴다.
  fireEvent.change(years, { target: { value: "2" } });
  expect(pick).toHaveBeenLastCalledWith({ at: 2097 });
  expect(container.querySelectorAll(".line-chart__line")).toHaveLength(2);

  const plot = container.querySelector(".line-chart__plot") as HTMLElement;
  plot.getBoundingClientRect = () => new DOMRect(0, 0, 500, 100);
  const point = (clientX: number, clientY: number) =>
    fireEvent.pointerMove(plot, { clientX, clientY });
  point(150, 95);
  expect(pick).toHaveBeenLastCalledWith({ at: 2096 });
  point(258, 46);
  expect(pick).toHaveBeenLastCalledWith({ dot: 0 });
  fireEvent.pointerLeave(plot, { pointerType: "mouse" });
  expect(pick).toHaveBeenLastCalledWith(undefined);
});

test("LineChart 는 값 없이 수만 있으면 막대만 그리고 막대에서 고른다", () => {
  const pick = vi.fn();
  const { container } = show(
    <LineChart
      label="해마다 거래 수"
      from={2095}
      to={2099}
      line={{ name: "가운데 값", of: [] }}
      bars={{ name: "거래 수", of: YEARS }}
      picked={undefined}
      onPick={pick}
      say={String}
      tick={String}
    />,
  );
  expect(container.querySelector(".line-chart__plot")).toBeNull();
  const bars = container.querySelector(".line-chart__bars") as HTMLElement;
  bars.getBoundingClientRect = () => new DOMRect(0, 0, 500, 40);
  fireEvent.pointerMove(bars, { clientX: 150, clientY: 5 });
  expect(pick).toHaveBeenLastCalledWith({ at: 2096 });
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

test("Form 은 빠진 칸마다 말하고 첫 칸으로 가며, 파일과 체크도 같고, 다 차면 부른다", async () => {
  const send = vi.fn();
  function Filled() {
    const [kind, setKind] = useState<string>();
    const [file, setFile] = useState<string>();
    const [agreed, setAgreed] = useState(false);
    const [reason, setReason] = useState<string>();
    const [day, setDay] = useState<string>();
    return (
      <Form onSubmit={send}>
        <FileUpload
          label="등기부"
          help="PDF"
          done={file}
          check={file ? undefined : "등기부를 올려 주세요."}
          onPick={({ name }) => setFile(name)}
        />
        <RadioCards
          label="종류"
          items={KINDS}
          value={kind}
          check={kind ? undefined : "종류를 골라 주세요."}
          onChange={setKind}
        />
        <Select
          label="이유"
          none="고르세요"
          options={KINDS}
          value={reason}
          check={reason ? undefined : "이유를 골라 주세요."}
          onChange={setReason}
        />
        <DatePicker
          label="시행일"
          value={day}
          check={day ? undefined : "시행일을 골라 주세요."}
          onChange={setDay}
        />
        <Checkbox
          label="동의"
          checked={agreed}
          check={agreed ? undefined : "동의해야 올릴 수 있어요."}
          onChange={setAgreed}
        />
        <Button type="submit" size="l">
          다음
        </Button>
      </Form>
    );
  }
  const { container } = show(<Filled />);
  const next = () => userEvent.click(screen.getByRole("button", { name: "다음" }));
  expect(screen.queryByText("등기부를 올려 주세요.")).toBeNull();
  await next();
  for (const words of [
    "등기부를 올려 주세요.",
    "종류를 골라 주세요.",
    "이유를 골라 주세요.",
    "시행일을 골라 주세요.",
    "동의해야 올릴 수 있어요.",
  ])
    expect(screen.getByText(words)).toBeTruthy();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: /등기부/ }));
  const input = container.querySelector<HTMLInputElement>("input[type=file]");
  await userEvent.upload(input as HTMLInputElement, new File(["a"], "등기부.pdf"));
  expect(screen.queryByText("등기부를 올려 주세요.")).toBeNull();
  await next();
  expect(document.activeElement).toBe(screen.getByRole("radio", { name: "가" }));
  await userEvent.click(screen.getByRole("radio", { name: "나" }));
  await next();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: /이유/ }));
  await userEvent.keyboard("{Enter}");
  await userEvent.click(screen.getByRole("option", { name: "가" }));
  await userEvent.click(screen.getByRole("checkbox", { name: "동의" }));
  await next();
  await userEvent.keyboard("20270105");
  expect(send).not.toHaveBeenCalled();
  await next();
  expect(send).toHaveBeenCalledOnce();
});

test("FileUpload 는 올린 파일의 이름이 보일 때 이미 빠진 칸이 아니다", () => {
  const missing: (boolean | undefined)[] = [];
  function Deed({ file }: { file?: string }) {
    useLayoutEffect(() => {
      const input = document.querySelector<HTMLInputElement>('input[type="file"]');
      missing.push(input?.validity.customError);
    });
    const check = file ? undefined : "등기부를 올려 주세요.";
    return <FileUpload label="등기부" help="PDF" done={file} check={check} onPick={noop} />;
  }
  const { rerender } = render(<Deed />);
  rerender(<Deed file="등기부.pdf" />);
  expect(missing).toEqual([true, false]);
});

test("FileUpload 는 틀린 파일이면 할 일을 누르기 전에 말하고, 올린 표시를 거두고, 보내지 않는다", async () => {
  const send = vi.fn();
  const field = (wrong?: string) => (
    <Form onSubmit={send}>
      <FileUpload label="등기부" help="PDF" done="등기부.jpg" wrong={wrong} onPick={noop} />
      <Button type="submit">다음</Button>
    </Form>
  );
  const { rerender } = show(field());
  expect(screen.getByText("등기부.jpg")).toBeTruthy();
  rerender(field("이 파일은 열 수 없어요."));
  expect(screen.getByRole("alert").textContent).toBe("이 파일은 열 수 없어요.");
  expect(screen.queryByText("등기부.jpg")).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: /등기부.*고르기/ }));
  await userEvent.click(screen.getByRole("button", { name: "다음" }));
  expect(send).not.toHaveBeenCalled();
  rerender(field());
  expect(screen.queryByRole("alert")).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "다음" }));
  expect(send).toHaveBeenCalledOnce();
});

test("글칸의 고칠 말은 다 고친 순간 사라지고, 다시 틀려도 떠나기 전에는 말하지 않는다", async () => {
  function Memo() {
    const [memo, setMemo] = useState("");
    return (
      <Form onSubmit={noop}>
        <TextField label="쓰는 곳" required value={memo} onChange={setMemo} />
        <Button type="submit">저장</Button>
      </Form>
    );
  }
  show(<Memo />);
  await userEvent.click(screen.getByRole("button", { name: "저장" }));
  expect(screen.getByText("쓰는 곳을 적어 주세요.")).toBeTruthy();
  await userEvent.keyboard("가");
  expect(screen.queryByText("쓰는 곳을 적어 주세요.")).toBeNull();
  await userEvent.keyboard("{Backspace}");
  expect(screen.queryByText("쓰는 곳을 적어 주세요.")).toBeNull();
});

test("Form 이 받은 서버의 거절은 그 칸에 보이고, 고치면 사라진다", async () => {
  function Login() {
    const [secret, setSecret] = useState("aaaa");
    return (
      <Form onSubmit={noop} errors={REFUSED}>
        <TextField label="비밀번호" name="password" secret value={secret} onChange={setSecret} />
      </Form>
    );
  }
  show(<Login />);
  expect(screen.getByText("비밀번호가 달라요.")).toBeTruthy();
  await userEvent.type(screen.getByLabelText("비밀번호"), "b");
  await userEvent.tab();
  expect(screen.queryByText("비밀번호가 달라요.")).toBeNull();
});
const REFUSED = { password: "비밀번호가 달라요." };

test("AmountField 는 쉼표를 넣고, 가운데를 고쳐도 커서가 그 숫자 곁에 있다", async () => {
  const seen = vi.fn();
  function Price() {
    const [value, setValue] = useState<number>();
    seen(value);
    return (
      <AmountField label="매매가" value={value} say={(won) => `${won}원`} onChange={setValue} />
    );
  }
  show(<Price />);
  const field = screen.getByRole<HTMLInputElement>("textbox", { name: "매매가" });
  await userEvent.type(field, "1234a567");
  expect(field.value).toBe("1,234,567");
  field.setSelectionRange(5, 5);
  await userEvent.keyboard("9");
  expect(field.value).toBe("12,349,567");
  expect(field.selectionStart).toBe(6);
  // 쉼표 바로 뒤에서 지우면 쉼표 앞의 숫자가 지워진다.
  field.setSelectionRange(3, 3);
  await userEvent.keyboard("{Backspace}");
  expect(field.value).toBe("1,349,567");
  expect(field.selectionStart).toBe(1);
  expect(seen).toHaveBeenLastCalledWith(1349567);
});

test("Panel 의 물음은 Esc 로 물음만 닫고, 그동안 판의 나머지는 눌리지 않는다", async () => {
  const [ask, panel] = [vi.fn(), vi.fn()];
  show(
    <Panel
      open
      title="매물"
      onClose={panel}
      ask={{ title: "내릴까요?", onClose: ask, children: <Button onPress={noop}>내리기</Button> }}
    >
      <Button onPress={noop}>고치기</Button>
    </Panel>,
  );
  expect(document.activeElement).toBe(screen.getByRole("dialog", { name: "내릴까요?" }));
  expect(screen.getByText("고치기").closest("[inert]")).toBeTruthy();
  await userEvent.keyboard("{Escape}");
  expect(ask).toHaveBeenCalledOnce();
  expect(panel).not.toHaveBeenCalled();
});

test("Panel 이 다음 것을 물으면 초점이 새 물음의 제목으로 간다: 처음 열 때와 물음의 칸을 쓰는 동안에는 옮기지 않는다", async () => {
  const asks = (question: string) => (
    <Panel title="매물 올리기" footer={<Button onPress={noop}>다음</Button>}>
      <PanelSection key={question} look="question" title={question}>
        <input aria-label="칸" />
      </PanelSection>
    </Panel>
  );
  const { rerender } = show(asks("얼마에 파나요?"));
  expect(document.activeElement).toBe(document.body);
  await userEvent.click(screen.getByRole("button", { name: "다음" }));
  rerender(<main>{asks("사진을 올려 주세요")}</main>);
  expect(document.activeElement).toBe(screen.getByRole("heading", { name: "사진을 올려 주세요" }));
  await userEvent.tab();
  expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "칸" }));
  // Enter 로 넘기면 쓰던 칸이 함께 사라진다.
  rerender(<main>{asks("누구에게 보여 줄까요?")}</main>);
  expect(document.activeElement?.textContent).toBe("누구에게 보여 줄까요?");
  const said = (question: string) => (
    <Panel title="매물 올리기">
      <PanelSection look="question" title={question}>
        <input aria-label="칸" />
      </PanelSection>
    </Panel>
  );
  rerender(<main>{said("누구에게 보여 줄까요?")}</main>);
  screen.getByRole("textbox", { name: "칸" }).focus();
  rerender(<main>{said("몇 층인가요?")}</main>);
  expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "칸" }));
});

test("초점을 쥔 Panel 이 다른 Panel 로 바뀌면 새 판의 물음이나 이름이 초점을 받는다", async () => {
  const at = (panel: ReactNode) => (
    <main>
      <Button onPress={noop}>열기</Button>
      {panel}
    </main>
  );
  const next = <Button onPress={noop}>다음</Button>;
  const { rerender } = render(
    at(
      <Panel key="0" title="불러오는 중">
        가
      </Panel>,
    ),
  );
  // 처음 여는 판이 다 불러온 판으로 바뀐 것은 초점을 옮길 일이 아니다.
  rerender(
    at(
      <Panel key="00" title="인증">
        가
      </Panel>,
    ),
  );
  await act(async () => {});
  expect(document.activeElement).toBe(document.body);
  rerender(at(null));
  await act(async () => {});
  screen.getByRole("button", { name: "열기" }).focus();
  rerender(
    at(
      <Panel key="1" title="인증" footer={next}>
        가
      </Panel>,
    ),
  );
  expect(document.activeElement?.textContent).toBe("열기");
  screen.getByRole("button", { name: "다음" }).focus();
  rerender(
    at(
      <Panel key="2" title="인증" footer={next}>
        <PanelSection look="question" title="등록증을 올려 주세요">
          나
        </PanelSection>
      </Panel>,
    ),
  );
  await act(async () => {});
  expect(document.activeElement?.textContent).toBe("등록증을 올려 주세요");
  screen.getByRole("button", { name: "다음" }).focus();
  rerender(
    at(
      <Panel key="3" title="내 소속" footer={next}>
        다
      </Panel>,
    ),
  );
  await act(async () => {});
  expect(document.activeElement).toBe(screen.getByRole("heading", { name: "내 소속" }));
});

test("PhotoUpload 는 첫 장을 빼면 초점이 고르는 단추로 가고, 뒤의 것을 대표로 옮긴다", async () => {
  const [move, remove] = [vi.fn(), vi.fn()];
  show(
    <PhotoUpload
      photos={[
        { id: "a", src: "data:," },
        { id: "b", src: "data:," },
      ]}
      onAdd={noop}
      onMove={move}
      onRemove={remove}
    />,
  );
  await userEvent.click(screen.getByRole("button", { name: /사진 2/ }));
  await userEvent.click(screen.getByRole("menuitem", { name: "대표 사진으로" }));
  expect(move).toHaveBeenCalledExactlyOnceWith(1, 0);
  await userEvent.click(screen.getByRole("button", { name: /대표 사진/ }));
  await userEvent.click(screen.getByRole("menuitem", { name: "빼기" }));
  expect(remove).toHaveBeenCalledExactlyOnceWith("a");
});

test("toast 는 한 줄을 알린다", async () => {
  show(<Toasts />);
  act(() => toast("관심에 담았어요"));
  expect(await screen.findByText("관심에 담았어요")).toBeTruthy();
  act(() => toast("링크를 복사했어요"));
  expect(await screen.findByText("링크를 복사했어요")).toBeTruthy();
  expect(screen.queryByText("관심에 담았어요")).toBeNull();
});

test("toast 는 한 일에만 체크가 붙고, 창이 열리면 사라진다", async () => {
  const windowed = (open: boolean) => (
    <>
      <Toasts />
      <Dialog open={open} onClose={noop} title="새로 만들기">
        새 링크를 만들어요
      </Dialog>
    </>
  );
  const { container, rerender } = show(windowed(false));
  act(() => toast("링크를 복사했어요"));
  await screen.findByText("링크를 복사했어요");
  expect(container.ownerDocument.querySelector(".toast svg")).toBeTruthy();
  act(() => toast("메모를 적어 주세요", { done: false }));
  await screen.findByText("메모를 적어 주세요");
  expect(container.ownerDocument.querySelector(".toast svg")).toBeNull();
  rerender(windowed(true));
  await screen.findByText("새 링크를 만들어요");
  expect(screen.queryByText("메모를 적어 주세요")).toBeNull();
});

test("toast 는 하지 못한 일을 번호를 옮겨 적을 만큼 더 둔다", () => {
  vi.useFakeTimers();
  try {
    show(<Toasts />);
    const said = () => screen.queryByText("오류 번호 8f1c2ab-ICN");
    act(() =>
      toast(
        <>
          보내지 못했어요
          <ErrorNumber number="8f1c2ab-ICN" />
        </>,
        { done: false },
      ),
    );
    act(() => vi.advanceTimersByTime(9_000));
    expect(said()).toBeTruthy();
    act(() => vi.advanceTimersByTime(2_000));
    expect(said()).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

const stand = (snapIndex: number) =>
  act(() => {
    document
      .querySelector("bottom-sheet")
      ?.dispatchEvent(new CustomEvent("snap-position-change", { detail: { snapIndex } }));
  });

test("BottomSheet 는 서기 전의 바닥을 내린 것으로 치지 않고, 선 자리를 알리고, 끝까지 내리면 닫는다", () => {
  const stop = vi.fn();
  const close = vi.fn();
  show(<Sheet onStop={stop} onClose={close} />);
  stand(0);
  expect(close).not.toHaveBeenCalled();
  stand(1);
  expect(stop).not.toHaveBeenCalled();
  stand(2);
  expect(stop).toHaveBeenLastCalledWith(1);
  stand(0);
  expect(close).toHaveBeenCalledOnce();
});

test("서버가 그린 BottomSheet 를 이어받아도 선 자리를 듣는다", () => {
  const stop = vi.fn();
  const container = document.body.appendChild(document.createElement("div"));
  container.innerHTML = renderToString(<Sheet onStop={stop} />);
  render(<Sheet onStop={stop} />, { container, hydrate: true });
  stand(1);
  stand(2);
  expect(stop).toHaveBeenLastCalledWith(1);
});

test("BottomSheet 의 높이는 단추로도 바뀌고, 글칸을 누르면 다 올라온다", async () => {
  // 시험의 브라우저는 끼운 칸이 판에서 물려받는 것을 모른다.
  const user = userEvent.setup({ pointerEventsCheck: 0 });
  const stop = vi.fn();
  show(<Sheet onStop={stop} />);
  await user.click(screen.getByRole("button", { name: "판 올리기" }));
  await user.click(screen.getByRole("button", { name: "판 올리기" }));
  await user.click(screen.getByRole("button", { name: "판 내리기" }));
  expect(stop.mock.calls).toEqual([[1], [2], [0]]);
  await user.click(screen.getByRole("textbox", { name: "이름" }));
  expect(stop).toHaveBeenLastCalledWith(2);
});

test("휴대폰의 폭은 CSS 와 부품이 같고, 그 폭에서 Popover 는 화면을 막는 창이 된다", async () => {
  expect(readFileSync("web/phone.css", "utf8")).toContain(`@media ${NARROW}`);
  await onPhone(async () => {
    show(
      <Popover title="가격" trigger={<Chip>가격</Chip>}>
        10억까지
      </Popover>,
    );
    await userEvent.click(screen.getByRole("button", { name: "가격" }));
    expect(screen.getByRole("dialog", { name: "가격" }).closest(".sheet-window")).toBeTruthy();
  });
});

const said: ChatBubble[] = [
  {
    id: "a",
    text: "토요일에 볼 수 있을까요?",
    when: "오전 10:02",
    day: "12월 24일",
    mine: true,
    read: true,
  },
  { id: "b", text: "네, 오전이면 좋아요.", when: "오전 10:20" },
];

function talk(items: ChatBubble[], more: Partial<ChatBubblesProps> = {}) {
  return (
    <main>
      <Panel open title="느티나무">
        <ChatBubbles who="느티나무" items={items} onResend={noop} {...more} />
      </Panel>
    </main>
  );
}

test("ChatBubbles 는 누가 한 말인지 읽어 주고, 못 간 글은 남아서 다시 보낼 수 있다", async () => {
  const resend = vi.fn();
  const mine = { id: "c", text: "정문에서 봬요.", when: "오전 10:21", mine: true };
  const { rerender } = render(talk([...said, { ...mine, state: "sending" }]));
  const log = screen.getByRole("log", { name: "느티나무 대화" });
  expect(log.textContent).toBe(
    "12월 24일나: 토요일에 볼 수 있을까요?읽음 오전 10:02느티나무: 네, 오전이면 좋아요.오전 10:20나: 정문에서 봬요.보내는 중",
  );
  const line = log.lastElementChild;
  rerender(talk([...said, { ...mine, state: "failed" }], { onResend: resend }));
  expect(line?.textContent).toBe("나: 정문에서 봬요.못 보냈어요다시 보내기");
  await userEvent.click(screen.getByRole("button", { name: "다시 보내기" }));
  expect(resend).toHaveBeenCalledExactlyOnceWith("c");
  rerender(talk([...said, { ...mine, state: "failed", why: "상대가 대화를 나갔어요." }]));
  expect(line?.textContent).toBe("나: 정문에서 봬요.상대가 대화를 나갔어요.");
  expect(screen.queryByRole("button", { name: "다시 보내기" })).toBeNull();
  rerender(talk([...said, mine]));
  expect(log.lastElementChild).toBe(line);
  expect(line?.textContent).toBe("나: 정문에서 봬요.오전 10:21");
});

test("ChatBubbles 는 상대가 치고 있는 것을 글들 밖에 보여서, 칠 때마다 읽어 주지 않는다", () => {
  const { rerender } = render(talk(said, { typing: true }));
  const typing = screen.getByText("느티나무 입력 중");
  expect(typing.closest("[role], [aria-live]")).toBeNull();
  expect(screen.queryByRole("button", { name: "새 글 보기" })).toBeNull();
  rerender(talk(said));
  expect(screen.queryByText("느티나무 입력 중")).toBeNull();
});

test("ChatBubbles 는 찾아온 글을 가운데에 보이고, 글이 없어도 무엇에 답했는지 보인다", () => {
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(noop);
  const answer = { id: "c", text: "", when: "", quote: { who: "느티나무", text: "네." } };
  const { rerender } = render(talk([...said, answer]));
  expect(screen.getByText("느티나무에게 답장")).toBeTruthy();
  expect(scroll).not.toHaveBeenCalled();
  rerender(talk([...said, answer], { found: "b" }));
  const found = document.querySelector(".chat__item--found");
  expect(found?.textContent).toContain("네, 오전이면 좋아요.");
  expect(scroll.mock.contexts).toEqual([found]);
  // 다른 판을 보고 와도 새 글이 온 것은 아니다.
  const kept = (mode: "hidden" | "visible") => (
    <Activity mode={mode}>{talk([...said, answer], { found: "b" })}</Activity>
  );
  cleanup();
  const back = render(kept("visible"));
  back.rerender(kept("hidden"));
  back.rerender(kept("visible"));
  expect(screen.queryByRole("button", { name: "새 글 보기" })).toBeNull();
  scroll.mockRestore();
});

const photo = (id: string) => ({
  id,
  src: `/small/${id}`,
  large: `/large/${id}`,
  width: 800,
  height: 600,
});

test("ChatBubbles 의 큰 사진은 눌러서 그 차례가 왔을 때만 부른다", async () => {
  const items = [{ id: "a", text: "", when: "오전 10:02", photos: ["1", "2", "3"].map(photo) }];
  const { rerender } = render(talk(items));
  const asked = () => [...document.querySelectorAll("img")].map((img) => img.getAttribute("src"));
  expect(asked()).toEqual(["/small/1", "/small/2", "/small/3"]);
  await userEvent.click(screen.getByRole("button", { name: "사진 3장 가운데 2 크게 보기" }));
  expect(asked().slice(3)).toEqual(["/small/1", "/large/2", "/small/3"]);
  rerender(talk([{ id: "a", text: "", when: "오전 10:02", gone: true }]));
  expect(asked()).toEqual([]);
});

test("ChatBubbles 는 지운 글의 내용을 보이지 않고, 글마다 할 일을 연다", async () => {
  const report = vi.fn();
  render(
    talk([
      {
        id: "a",
        text: "계좌로 먼저 보내 주세요",
        when: "오전 10:02",
        gone: true,
        photos: [photo("1")],
        acts: [{ label: "신고하기", onPress: report }],
      },
    ]),
  );
  const log = screen.getByRole("log", { name: "느티나무 대화" });
  expect(log.textContent).toBe("느티나무: 지운 글이에요오전 10:02");
  await userEvent.click(screen.getByRole("button", { name: "이 글에서 할 일" }));
  await userEvent.click(screen.getByRole("menuitem", { name: "신고하기" }));
  expect(report).toHaveBeenCalledOnce();
});

test("ChatBubbles 의 때와 할 일은 글의 마지막 것 옆에 한 번만 오고, 답하는 글과 카드를 읽어 준다", () => {
  const answered = { who: "나", text: "도면이 있으세요?" };
  const act = { label: "신고하기", onPress: noop };
  const { rerender } = render(
    talk([{ id: "a", text: "여기요", when: "오전 10:02", photos: [photo("1")], acts: [act] }]),
  );
  const log = screen.getByRole("log", { name: "느티나무 대화" });
  const lines = () => [...log.querySelectorAll(".chat__line")].map((line) => line.textContent);
  expect(lines()).toEqual(["느티나무: ", "여기요오전 10:02"]);
  expect(screen.getAllByRole("button", { name: "이 글에서 할 일" })).toHaveLength(1);
  rerender(
    talk([{ id: "a", text: "네.", when: "오전 10:02", quote: answered, card: <p>방문 약속</p> }]),
  );
  expect(lines()).toEqual(["느티나무: 나에게 답장도면이 있으세요?네.", "방문 약속오전 10:02"]);
});

test("보내는 칸은 「더 보내기」에 보낼 것을 모으고, 답하는 글을 그만둘 수 있다", async () => {
  const [visit, drop] = [vi.fn(), vi.fn()];
  render(
    <MultilineTextField
      label="보낼 글"
      value=""
      onChange={noop}
      onSend={noop}
      more={[{ label: "방문 약속", icon: "calendar", onPress: visit }]}
      quote={{ who: "느티나무", text: "도면이 있으세요?", onRemove: drop }}
    />,
  );
  await userEvent.click(screen.getByRole("button", { name: "더 보내기" }));
  expect(screen.queryByRole("menuitem", { name: "사진" })).toBeNull();
  await userEvent.click(screen.getByRole("menuitem", { name: "방문 약속" }));
  expect(visit).toHaveBeenCalledOnce();
  await userEvent.click(screen.getByRole("button", { name: "답장 그만두기" }));
  expect(drop).toHaveBeenCalledOnce();
  expect(document.activeElement).toBe(screen.getByRole("textbox"));
});

test("보내는 칸은 사진만으로도 보내고, 사진이 있으면 무엇을 올리면 안 되는지 말한다", async () => {
  const [send, remove, picked] = [vi.fn(), vi.fn(), vi.fn()];
  const field = (photos: { id: string; src: string }[]) => (
    <MultilineTextField
      label="보낼 글"
      value=""
      onChange={noop}
      onSend={send}
      photos={{ picked: photos, onPick: picked, onRemove: remove, note: "신분증은 안 돼요." }}
    />
  );
  const { container, rerender } = render(field([]));
  await userEvent.click(screen.getByRole("button", { name: "보내기" }));
  expect(send).not.toHaveBeenCalled();
  expect(screen.queryByText("신분증은 안 돼요.")).toBeNull();
  const file = new File(["x"], "a.jpg", { type: "image/jpeg" });
  await userEvent.upload(container.querySelector("input[type=file]") as HTMLInputElement, file);
  expect(picked).toHaveBeenCalledExactlyOnceWith([file]);
  rerender(field([{ id: "1", src: "/1" }]));
  expect(screen.getByText("신분증은 안 돼요.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "사진 1 빼기" }));
  expect(remove).toHaveBeenCalledExactlyOnceWith("1");
  expect(send).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "보내기" }));
  expect(send).toHaveBeenCalledOnce();
});

test("ChatBubbles 는 쓴 사람을 이어 쓴 글의 맨 위에 한 번만 보인다", () => {
  const of = (id: string, by?: string, day?: string): ChatBubble => ({
    id,
    text: id,
    when: "",
    by,
    ...(day && { day }),
  });
  const lee = "이도윤 소속공인중개사";
  render(
    talk([
      of("a", lee, "어제"),
      of("b", lee),
      of("c"),
      of("d", lee),
      of("e", "박서준"),
      of("f", "박서준", "오늘"),
    ]),
  );
  const log = screen.getByRole("log", { name: "느티나무 대화" });
  const lines = [...log.children].map((line) => line.querySelector(".chat__by")?.textContent);
  expect(lines).toEqual([lee, undefined, undefined, lee, "박서준", "박서준"]);
});

test("지난 글을 읽는 중에 받은 글은 자리를 옮기지 않고 단추로 알리고, 내가 보낸 글은 바로 보인다", async () => {
  const heard = { id: "c", text: "정문에서 뵐게요.", when: "오전 10:21" };
  const { rerender } = render(talk(said));
  const log = screen.getByRole("log", { name: "느티나무 대화" });
  const box = log.closest(".scroll__box") as HTMLElement;
  Object.defineProperties(box, { scrollHeight: { value: 900 }, clientHeight: { value: 300 } });
  const readOld = () => {
    for (const top of [600, 100]) {
      box.scrollTop = top;
      fireEvent.scroll(box);
    }
  };
  rerender(talk([...said, heard]));
  expect(screen.queryByRole("button", { name: "새 글 보기" })).toBeNull();
  readOld();
  rerender(talk([...said, heard, { ...heard, id: "d" }]));
  expect(box.scrollTop).toBe(100);
  await userEvent.click(screen.getByRole("button", { name: "새 글 보기" }));
  expect(screen.queryByRole("button", { name: "새 글 보기" })).toBeNull();
  expect(document.activeElement).toBe(log);
  readOld();
  rerender(talk([...said, { id: "e", text: "네.", when: "오전 10:22", mine: true }]));
  expect(box.scrollTop).toBe(900);
});

test("글만 긴 판은 글자판으로 굴릴 수 있고, 누를 것이 있거나 다 보이면 멈추는 자리가 하나 더 생기지 않는다", () => {
  const long = (inside: ReactElement) => (
    <Panel open title="실거래">
      {inside}
    </Panel>
  );
  const { container, rerender } = render(long(<p>2026년 10월</p>));
  const box = container.querySelector(".scroll__box") as HTMLElement;
  expect(box.hasAttribute("tabindex")).toBe(false);
  Object.defineProperties(box, { scrollHeight: { value: 900 }, clientHeight: { value: 300 } });
  fireEvent.scroll(box);
  expect(box.tabIndex).toBe(0);
  rerender(long(<a href="/deals">모두 보기</a>));
  fireEvent.scroll(box);
  expect(box.hasAttribute("tabindex")).toBe(false);
});

test("Panel 의 머리는 이름이 위로 굴러 나가 있는 동안 제목 대신 그 이름을 보인다", () => {
  const { container } = render(
    <Panel title="필지">
      <PanelSection>
        <PanelName>가상동 1</PanelName>
      </PanelSection>
    </Panel>,
  );
  const [box, name] = [".scroll__box", "[data-panel-name]"].map((at) =>
    container.querySelector(at),
  );
  const head = container.querySelector(".panel__name");
  let bottom = 60;
  vi.spyOn(name as Element, "getBoundingClientRect").mockImplementation(
    () => ({ bottom }) as DOMRect,
  );
  vi.spyOn(box as Element, "getBoundingClientRect").mockReturnValue({ top: 56 } as DOMRect);
  fireEvent.scroll(box as Element);
  expect(head?.textContent).toBe("필지");
  bottom = 40;
  fireEvent.scroll(box as Element);
  expect(head?.textContent).toBe("가상동 1");
  bottom = 60;
  fireEvent.scroll(box as Element);
  expect(head?.textContent).toBe("필지");
});

test("ChatBubbles 는 위 끝에서 지난 글을 한 번만 부르고, 글이 붙으면 다시 부르고, 못 부르면 단추를 준다", async () => {
  let reach: () => void = noop;
  const real = window.IntersectionObserver;
  window.IntersectionObserver = class {
    constructor(seen: (entries: { isIntersecting: boolean }[]) => void) {
      reach = () => seen([{ isIntersecting: true }]);
    }
    observe() {}
    disconnect() {}
  } as unknown as typeof IntersectionObserver;
  try {
    const load = vi.fn();
    const { rerender } = render(talk(said, { earlier: { onLoad: load } }));
    act(() => reach());
    act(() => reach());
    expect(load).toHaveBeenCalledTimes(1);
    const old = [{ id: "z", text: "안녕하세요", when: "오전 9:00" }, ...said];
    rerender(talk(old, { earlier: { onLoad: load } }));
    act(() => reach());
    expect(load).toHaveBeenCalledTimes(2);
    rerender(talk(old, { earlier: { onLoad: load, failed: true } }));
    await userEvent.click(screen.getByRole("button", { name: "다시 불러오기" }));
    expect(load).toHaveBeenCalledTimes(3);
  } finally {
    window.IntersectionObserver = real;
  }
});

test("글 보내는 칸은 Enter 로 보내고, 한글을 맺는 Enter 와 빈 글과 Shift+Enter 는 보내지 않는다", async () => {
  const send = vi.fn();
  function Write() {
    const [text, setText] = useState("");
    return (
      <MultilineTextField
        label="보낼 글"
        value={text}
        onChange={setText}
        onSend={() => send(text)}
      />
    );
  }
  show(<Write />);
  const box = screen.getByRole("textbox", { name: "보낼 글" });
  await userEvent.click(screen.getByRole("button", { name: "보내기" }));
  expect(document.activeElement).toBe(box);
  await userEvent.type(box, "안녕{Shift>}{Enter}{/Shift}하세요");
  fireEvent.keyDown(box, { key: "Enter", isComposing: true });
  fireEvent.keyDown(box, { key: "Enter", keyCode: 229 });
  expect(send).not.toHaveBeenCalled();
  await userEvent.keyboard("{Enter}");
  expect(send).toHaveBeenCalledExactlyOnceWith("안녕\n하세요");
});

test("눌러도 아무 일이 없는 단추는 타입이 막는다", () => {
  const dead = [
    // @ts-expect-error 하는 일이 없다.
    <Button key="a">저장</Button>,
    // @ts-expect-error 하는 일이 없다.
    <IconButton key="b" icon="heart" label="관심" />,
    // @ts-expect-error 하는 일이 없다.
    <MapButton key="c" icon="list" label="실거래" />,
  ];
  expect(dead).toHaveLength(3);
});

const Two = ({ at }: { at?: "가" | "나" }) => (
  <AnimatePresence>
    {at ? (
      <Panel key={at} title={at} onClose={noop}>
        <PanelSection>{at}의 내용</PanelSection>
      </Panel>
    ) : null}
  </AnimatePresence>
);
test("다른 판으로 바뀌면 앞 판은 옅어지는 동안만 눌리지 않는 채로 남는다", async () => {
  const { rerender } = render(<Two at="가" />);
  const first = screen.getByRole("region", { name: "가" });
  rerender(<Two at="나" />);
  expect(first.inert).toBe(true);
  expect(screen.getByRole("region", { name: "나" }).inert).toBe(false);
  fireEvent.animationEnd(first);
  await waitFor(() => expect(first.isConnected).toBe(false));
  rerender(<Two />);
  fireEvent.animationEnd(screen.getByText("나의 내용").closest(".panel") as Element);
  await waitFor(() => expect(screen.queryByText("나의 내용")).toBeNull());
});

test("머리가 글이 아닌 판도 화면 낭독기가 찾아갈 제목이 있다", () => {
  render(
    <Panel
      open
      label="매물과 산업단지"
      title={<SegmentedControl label="볼 것" items={KINDS} value="a" onChange={noop} />}
    >
      글
    </Panel>,
  );
  expect(screen.getByRole("heading", { level: 2, name: "매물과 산업단지" })).toBeTruthy();
});

test("이미 닫힌 판이 화면에서 빠져도 자리에 남지 않는다", async () => {
  const Closed = ({ on }: { on: boolean }) => (
    <AnimatePresence>
      {on ? (
        <Panel key="a" open={false} title="가">
          글
        </Panel>
      ) : (
        <Panel key="b" title="나">
          글
        </Panel>
      )}
    </AnimatePresence>
  );
  const { container, rerender } = render(<Closed on />);
  rerender(<Closed on={false} />);
  await waitFor(() => expect(container.querySelectorAll(".panel")).toHaveLength(1));
});

test.each([
  ["above", true, "false"],
  ["above-open", true, "true"],
  ["below", false, undefined],
  ["none", false, undefined],
] as const)("휴대폰에서 판의 오른쪽 절반은 %s 자리로 간다", async (narrow, folds, expanded) => {
  await onPhone(() => {
    show(
      <Panel
        title="사업자 인증"
        aside={{ title: "올린 등록증", items: [{ id: "a", children: "한울정밀" }], narrow }}
      >
        <PanelSection>적는 칸</PanelSection>
      </Panel>,
    );
    const fold = screen.queryByRole("button", { name: /올린 등록증/ });
    expect(fold !== null).toBe(folds);
    expect(fold?.getAttribute("aria-expanded") ?? undefined).toBe(expanded);
    const text = document.querySelector(".panel")?.textContent ?? "";
    expect(text.includes("한울정밀")).toBe(narrow !== "none");
    if (narrow === "below") expect(text.indexOf("적는 칸")).toBeLessThan(text.indexOf("한울정밀"));
  });
});

test("SkipToPage 는 화면의 첫 제목으로, 제목이 없으면 화면으로 간다", () => {
  const skipped = (inside: ReactNode) => {
    const page = createRef<HTMLElement>();
    show(
      <>
        <SkipToPage page={page} />
        <a href="#/map">지도</a>
        <main ref={page}>{inside}</main>
      </>,
    );
    fireEvent.click(screen.getByRole("button", { name: "메뉴 건너뛰기" }));
    const at = document.activeElement?.localName;
    cleanup();
    return at;
  };
  expect([skipped(<h2>내 매물</h2>), skipped("아직 없음")]).toEqual(["h2", "main"]);
});

test("Divider 는 빈 자리의 선을 빼놓는다", () => {
  show(<Divider items={["공장", false, "", "가람시"]} />);
  expect(document.querySelectorAll(".divided__item")).toHaveLength(2);
});

test("표의 단추 칸은 좁은 화면에서 그 줄 아래로 내려온다", async () => {
  const table = (
    <Table
      label="직원"
      columns={[
        { title: "직원", rowHeader: true, cell: (row: string) => row },
        {
          title: "할 일",
          drops: true,
          cell: (row: string) => (row === "가" ? <Button onPress={noop}>내보내기</Button> : null),
        },
      ]}
      rows={["가", "나"]}
      rowKey={(row) => row}
    />
  );
  show(table);
  expect(screen.getAllByRole("columnheader")).toHaveLength(2);
  expect(screen.getAllByRole("row")).toHaveLength(3);
  cleanup();
  await onPhone(() => {
    show(table);
    expect(screen.getAllByRole("columnheader")).toHaveLength(1);
    expect(screen.getAllByRole("row")).toHaveLength(4);
    expect(screen.getByRole("button", { name: "내보내기" }).closest(".table__below")).toBeTruthy();
  });
});

test("스크립트가 붙기 전에 적은 글은 붙은 뒤에도 남는다", async () => {
  const Fields = () => {
    const [name, setName] = useState("");
    const [why, setWhy] = useState("");
    const [price, setPrice] = useState<number>();
    const [place, setPlace] = useState("");
    const [found, setFound] = useState("");
    return (
      <I18nProvider locale="ko-KR">
        <TextField label="이메일" value={name} onChange={setName} />
        <MultilineTextField label="이유" value={why} onChange={setWhy} />
        <AmountField label="매매가" value={price} onChange={setPrice} say={String} />
        <SearchSuggest
          label="지역"
          none=""
          groups={[]}
          onPick={noop}
          value={place}
          onChange={setPlace}
        />
        <SearchField label="이름" value={found} onSearch={setFound} />
        <output>{[name, why, price, place].join("|")}</output>
      </I18nProvider>
    );
  };
  const container = document.body.appendChild(document.createElement("main"));
  container.innerHTML = renderToString(<Fields />);
  const fields = [...container.querySelectorAll<HTMLInputElement>("input, textarea")].filter(
    ({ type }) => type !== "hidden",
  );
  const early = ["a@b.c", "그냥", "5000", "가람", "정밀"];
  expect(fields).toHaveLength(early.length);
  for (const [at, field] of fields.entries()) field.value = early[at] ?? "";
  render(<Fields />, { container, hydrate: true });
  await waitFor(() =>
    expect(container.querySelector("output")?.textContent).toBe("a@b.c|그냥|5000|가람"),
  );
  // 다른 칸을 고쳐 다시 그려도 그대로다.
  await userEvent.type(fields[0] as HTMLInputElement, "d");
  expect(fields.map(({ value }) => value)).toEqual(["a@b.cd", "그냥", "5,000", "가람", "정밀"]);
});
