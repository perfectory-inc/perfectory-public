import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { beforeEach, expect, it, vi } from "vitest";

const standing = vi.fn();
const document = vi.fn();
const upload = vi.fn();
const claim = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({}) }));
vi.mock("@/lib/members/organizations", async (original) => ({
  ...(await original<object>()),
  fetchMyStanding: () => standing(),
  fetchDocument: (id: string) => document(id),
  uploadDocument: (...args: unknown[]) => upload(...args),
  claim: (...args: unknown[]) => claim(...args),
}));

import { InquiryAddress } from "@/components/members/inquiry";
import { MyOrganizations } from "@/components/organizations/my-organizations";
import koMessages from "@/lib/i18n/ko.json";

const T = koMessages.organization;
const NAMED = T.nextStep.fields_differ.replace(
  "{fields}",
  `${T.business.field.trade_name}, ${T.business.field.address}`,
);
const READ = {
  document_id: "d",
  kind: "business_certificate",
  recorded_at: "2026-12-24T00:00:00Z",
  state: "read",
  reason: null,
  certificate: {
    registration_number: "9999900001",
    trade_name: "합성 상회",
    representatives: ["합성대표"],
    representatives_missing: false,
    opened_on: "2020-01-02",
    address: "예시로 99",
    sectors: ["제조업"],
    items: ["금속 가공"],
    corporate_registration_number: null,
    unsure: ["address"],
  },
};

const button = (name: string) => screen.queryByRole("button", { name });
const box = (name: string) => screen.queryByRole("textbox", { name });
const choose = (name: string) => fireEvent.click(screen.getByRole("radio", { name }));

/** 화면을 열고 `words` 가 보일 때까지 기다려요. */
async function open(words: string = T.choose.which, inquiry?: string): Promise<void> {
  render(
    <NextIntlClientProvider locale="ko" messages={koMessages}>
      <QueryClientProvider client={new QueryClient()}>
        <InquiryAddress value={inquiry}>
          <MyOrganizations />
        </InquiryAddress>
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );
  await screen.findByText(words);
}

beforeEach(() => {
  vi.resetAllMocks();
  sessionStorage.clear();
  standing.mockResolvedValue({ memberships: [], claims: [] });
});

it("고른 쪽의 신청만 보이고, 바꿔 골라도 적던 것은 남아요", async () => {
  await open();
  expect([box(T.office.registration), button(T.certificate.byHand)]).toEqual([null, null]);
  choose(T.choose.kind.brokerage);
  expect(button(T.certificate.byHand)).toBeNull();
  const office = () => box(T.office.registration) as HTMLInputElement;
  fireEvent.change(office(), { target: { value: "99999-2026-00001" } });
  choose(T.choose.kind.business);
  expect(office()).toBeNull();
  expect(button(T.certificate.byHand)).not.toBeNull();
  choose(T.choose.kind.brokerage);
  expect(office().value).toBe("99999-2026-00001");
});

const member = (kind: "brokerage" | "business") => ({
  member_id: "m",
  organization: {
    organization_id: "o",
    kind,
    name: "합성 상회",
    sigungu_code: null,
    registration_number: "9999900001",
    standing: "open",
  },
  role: kind === "business" ? "representative" : "broker",
  joined_at: "2026-12-01T00:00:00Z",
});
const claimed = (state: string, next_step: string | null = null) => ({
  claim_id: `c-${state}`,
  kind: "business",
  name: "합성 상회",
  state,
  next_step,
  differing_fields: [] as string[],
  organization_id: state === "joined" ? "o" : null,
  claimed_at: "2026-12-24T00:00:00Z",
  decided_at: "2026-12-24T01:00:00Z",
});
const question = () => screen.queryByRole("group", { name: T.choose.which });

it("신청 중이면 어느 쪽인지 다시 묻지 않아요", async () => {
  standing.mockResolvedValue({ memberships: [], claims: [claimed("waiting")] });
  await open(T.claims.state.waiting);
  expect([question(), button(T.choose.another)]).toEqual([null, null]);
});

it("사업자로 인증된 뒤에는 묻지 않고, 다른 사업자는 작은 단추로 열어요", async () => {
  standing.mockResolvedValue({ memberships: [member("business")], claims: [claimed("joined")] });
  await open(T.claims.state.joined);
  expect([question(), button(T.certificate.byHand)]).toEqual([null, null]);
  fireEvent.click(button(T.choose.another) as HTMLElement);
  expect(question()).toBeNull();
  expect(button(T.certificate.byHand)).not.toBeNull();
});

it("사무소에 속해 있으면 아무것도 묻지 않아요", async () => {
  standing.mockResolvedValue({ memberships: [member("brokerage")], claims: [] });
  await open("합성 상회");
  expect([question(), button(T.choose.another)]).toEqual([null, null]);
});

it("거절되면 다시 신청하기를 눌러야 열리고, 문의는 받을 주소가 있을 때만 보여요", async () => {
  standing.mockResolvedValue({ memberships: [], claims: [claimed("refused", "contact_us")] });
  await open(T.nextStep.contact_us);
  expect(question()).toBeNull();
  expect(screen.queryByRole("link", { name: /문의하기/ })).toBeNull();
  fireEvent.click(button(T.claims.again) as HTMLElement);
  expect(question()).not.toBeNull();
  expect(button(T.certificate.byHand)).not.toBeNull();
  cleanup();

  await open(T.nextStep.contact_us, "help@example.invalid");
  expect(screen.getByRole("link", { name: /문의하기/ }).getAttribute("href")).toBe(
    "mailto:help@example.invalid",
  );
});

it("인증된 곳에서 나갔으면 그 신청은 사라지고 다시 처음처럼 물어요", async () => {
  standing.mockResolvedValue({ memberships: [], claims: [claimed("joined")] });
  await open();
  expect(screen.queryByText(T.claims.state.joined)).toBeNull();
});

it("올린 등록증을 이어 읽어, 흐리게 읽힌 칸만 열고 그 서류와 함께 신청해요", async () => {
  sessionStorage.setItem("gongzzang:business-certificate", "d");
  document.mockResolvedValue(READ);
  claim.mockResolvedValue({ state: "refused", next_step: "check_values" });
  await open();
  choose(T.choose.kind.business);
  const address = (await screen.findByRole("textbox", {
    name: T.business.field.address,
  })) as HTMLInputElement;
  expect(address.value).toBe("예시로 99");
  expect(box(T.business.field.trade_name)).toBeNull();
  expect(screen.getByText("999-99-00001")).toBeTruthy();

  fireEvent.click(screen.getByRole("button", { name: T.business.submit }));
  expect((await screen.findByRole("alert")).textContent).toBe(T.nextStep.check_values);
  expect(claim.mock.calls[0]?.[0]).toMatchObject({
    kind: "business",
    registration_number: "9999900001",
    certificate_id: "d",
  });
});

it("올리지 못해도 신청을 막지 않아요: 칸이 열리고 까닭을 말해요", async () => {
  upload.mockRejectedValue(new Error("network"));
  await open();
  choose(T.choose.kind.business);
  const file = new File(["%PDF"], "c.pdf", { type: "application/pdf" });
  fireEvent.change(screen.getByLabelText(T.certificate.upload), { target: { files: [file] } });
  await waitFor(() => expect(box(T.business.field.trade_name)).not.toBeNull());
  expect(screen.getByRole("status").textContent).toBe(T.certificate.error);
});

it("맞지 않았던 서류는 그 자리에서 그것만 다시 올려요", async () => {
  const refused = claimed("refused", "replace_power_of_attorney");
  standing.mockResolvedValue({ memberships: [], claims: [refused] });
  await open(T.nextStep.replace_power_of_attorney);
  const file = () =>
    screen.queryByLabelText(new RegExp(`${T.business.powerOfAttorney}.*${T.paper.upload}`), {
      selector: "input",
    });
  expect(file()).toBeNull();
  fireEvent.click(screen.getByLabelText(T.paper.statement));
  expect(file()).not.toBeNull();
  expect(button(T.claims.again)).toBeNull();
});

it("흐린 등록증을 직원이 보는 동안에도 더 선명한 사진으로 다시 신청할 수 있어요", async () => {
  standing.mockResolvedValue({
    memberships: [],
    claims: [claimed("waiting", "retake_certificate")],
  });
  await open(T.claims.state.unclear);
  expect([question(), screen.queryByRole("alert")]).toEqual([null, null]);
  fireEvent.click(button(T.claims.again) as HTMLElement);
  expect(button(T.certificate.byHand)).not.toBeNull();
});

it("국세청 기록과 다른 칸을 짚고, 등록증이 도움이 될 때만 올리라고 해요", async () => {
  await open();
  choose(T.choose.kind.business);
  fireEvent.click(button(T.certificate.byHand) as HTMLElement);
  const write = (label: string, value: string) =>
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
  write(T.business.field.registration_number, "9999900001");
  write(T.business.field.trade_name, "합성 상회");
  write(T.business.field.representative_name, "합성대표");
  write(T.business.field.opened_on, "2020-01-02");
  write(T.business.field.address, "예시로 99");
  const refusedFor = async (...differing_fields: string[]) => {
    claim.mockResolvedValue({ ...claimed("refused", "check_values"), differing_fields });
    fireEvent.click(button(T.business.submit) as HTMLElement);
    await waitFor(() =>
      expect(screen.queryAllByText(T.business.differs)).toHaveLength(
        differing_fields.includes("representative") ? 0 : 2,
      ),
    );
  };
  await refusedFor("trade_name", "address");
  expect(screen.getByRole("alert").textContent).toBe(NAMED);
  await refusedFor("registration_number", "opened_on", "representative");
  expect(await screen.findAllByText(T.business.oneOfThree)).toHaveLength(3);
  expect(screen.getByRole("alert").textContent).toBe(T.nextStep.one_of_three_differs);
});

it("나중에 거절된 신청의 카드도 다른 칸의 이름을 말해요", async () => {
  standing.mockResolvedValue({
    memberships: [],
    claims: [
      { ...claimed("refused", "check_values"), differing_fields: ["trade_name", "address"] },
    ],
  });
  await open(NAMED);
});

it("대표를 대신하는 직원은 확인하고 서류 두 장을 올려 신청해요", async () => {
  await open();
  choose(T.choose.kind.business);
  fireEvent.click(button(T.certificate.byHand) as HTMLElement);
  for (const [field, value] of Object.entries({
    registration_number: "9999900001",
    trade_name: "합성 상회",
    representative_name: "합성대표",
    opened_on: "2020-01-02",
    address: "예시로 99",
  }))
    fireEvent.change(
      screen.getByLabelText(T.business.field[field as keyof typeof T.business.field]),
      { target: { value } },
    );
  choose(T.business.delegate);
  const paper = (label: string) =>
    screen.getByLabelText<HTMLInputElement>(new RegExp(`^${label}.*${T.paper.upload}`));
  // Pressed before the statement, it says where to go instead of opening nothing.
  fireEvent.click(
    screen.getByRole("button", { name: `${T.business.powerOfAttorney} ${T.paper.upload}` }),
  );
  expect(screen.getByRole("alert").textContent).toBe(T.paper.stateFirst);
  expect(window.document.activeElement).toBe(screen.getByLabelText(T.paper.statement));
  fireEvent.click(screen.getByLabelText(T.paper.statement));
  expect(screen.queryByText(T.paper.stateFirst)).toBeNull();
  upload.mockImplementation((kind: string) => Promise.resolve({ document_id: kind }));
  const file = new File(["%PDF"], "p.pdf", { type: "application/pdf" });
  for (const label of [T.business.powerOfAttorney, T.business.sealCertificate])
    fireEvent.change(paper(label), { target: { files: [file] } });
  await waitFor(() => expect(screen.getAllByText(T.paper.uploaded)).toHaveLength(2));
  for (const kind of ["power_of_attorney", "seal_certificate"])
    expect(upload).toHaveBeenCalledWith(kind, file, { listingId: undefined, stated: true });
  claim.mockResolvedValue(claimed("waiting"));
  fireEvent.click(button(T.business.submit) as HTMLElement);
  await waitFor(() =>
    expect(claim.mock.calls[0]?.[0]).toMatchObject({
      delegated: {
        power_of_attorney_id: "power_of_attorney",
        seal_certificate_id: "seal_certificate",
      },
    }),
  );
  await waitFor(() => expect(button(T.business.submit)).toBeNull());
});

it("명부에 아직 없는 사무소의 신청은 기다리면 된다고 말해요", async () => {
  standing.mockResolvedValue({
    memberships: [],
    claims: [{ ...claimed("checking"), kind: "brokerage", name: null }],
  });
  await open(T.claims.state.unlisted);
  expect(question()).toBeNull();
  fireEvent.click(button(T.claims.fixNumber) as HTMLElement);
  expect(box(T.office.registration)).not.toBeNull();
});
