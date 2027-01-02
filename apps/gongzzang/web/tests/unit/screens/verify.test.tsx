import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import BusinessPage from "@/app/(authenticated)/me/business/page";
import type { Membership } from "@/lib/data/membership";
import { ROUTES } from "@/lib/routes";
import { Verify } from "@/screens/business/verify";
import { canOf } from "../../selling";
import { answerPlatform, notPhoto, openPhotos, press, refusal, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }));
vi.mock("next/navigation", () => ({ useRouter: () => router, usePathname: () => "/me/business" }));
vi.mock("@/screens/frame/map-board", () => ({
  MapBoard: ({ children }: { children: React.ReactNode }) => children,
}));

const T = words.business;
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
const claimed = (state: string, next_step: string | null = null, over = {}) => ({
  claim_id: `c-${state}-${next_step}`,
  kind: "business",
  name: "합성 상회",
  state,
  next_step,
  being_checked: null as string | null,
  differing_fields: [] as string[],
  organization_id: state === "joined" ? "o" : null,
  claimed_at: new Date().toISOString(),
  decided_at: null,
  ...over,
});
const member = (kind: "brokerage" | "business") => ({
  member_id: "m",
  organization: {
    organization_id: "o",
    kind,
    name: "합성 상회",
    sigungu_code: null,
    registration_number: null,
    corporate_registration_number: null,
    workplaces: [{ registration_number: "9999900001", trade_name: "합성 상회", standing: "open" }],
    standing: "open",
  },
  role: "representative",
  can: canOf(kind, "representative"),
  joined_at: "2026-12-01T00:00:00Z",
});
/** 서버가 말하는 서류의 조건. 지금의 값과 일부러 달라요. */
const ASKED = {
  max_bytes: 7 * 1024 ** 2,
  media_types: ["image/png"],
  by_claimant: [
    {
      claimant: "business_agent",
      papers: [
        { kind: "power_of_attorney", required: true, issued_within_months: null },
        { kind: "seal_certificate", required: true, issued_within_months: 5 },
      ],
    },
  ],
} as unknown as Membership["claim_papers"];

let memberships: unknown[] = [];
let claims: unknown[] = [];
let answer: (body: unknown) => Response = () => Response.json(claimed("checking"));
let uploads = 0;
/** 서류를 이 상태로 거절해요. */
let refuse: number | undefined;
/** 인증을 거두는 요청의 답. */
let withdrawn: () => Response;
let sent: ReturnType<typeof answerPlatform>;

beforeEach(() => {
  vi.clearAllMocks();
  sessionStorage.clear();
  memberships = [];
  claims = [];
  uploads = 0;
  refuse = undefined;
  withdrawn = () => new Response(null, { status: 204 });
  sent = answerPlatform((call, body) => {
    const read = {
      "GET /me/memberships": memberships,
      "GET /me/claims": claims,
      "GET /me/documents/d": READ,
    }[call];
    if (read) return Response.json(read);
    if (call.startsWith("POST /me/documents")) {
      if (refuse) return Response.json({ code: "body-too-large" }, { status: refuse });
      uploads += 1;
      return Response.json({ ...READ, document_id: `paper-${uploads}` }, { status: 201 });
    }
    if (call === "POST /me/claims") return answer(body);
    if (call.startsWith("DELETE /me/claims/")) return withdrawn();
    if (call.startsWith("POST /me/claims/")) return Response.json(claimed("waiting"));
    return undefined;
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const pick = async (name: string) => {
  fireEvent.click(await screen.findByRole("radio", { name: new RegExp(`^${name}`) }));
};
const start = async (kind: "business" | "brokerage") => {
  show(<Verify more={false} />);
  await pick(T.which[kind]);
  press(T.which.next);
};
/** 올린 등록증을 확인하고 대표로 골라, 내기 직전까지. */
const toPerson = async () => {
  sessionStorage.setItem("gongzzang:business-certificate", "d");
  await start("business");
  await screen.findByText(T.values.title);
  press(T.values.same);
  await screen.findByRole("radio", { name: new RegExp(`^${T.who.self}`) });
};

it("고르지 않고 누르면 넘어가지 않고 무엇을 할지 말해요", async () => {
  show(<Verify more={false} />);
  await screen.findByRole("radio", { name: new RegExp(`^${T.which.business}`) });
  press(T.which.next);
  expect(await screen.findByText(T.which.check)).toBeTruthy();
  expect(screen.queryByText(T.certificate.title)).toBeNull();
});

it("읽은 값으로 칸을 채우고, 흐린 칸을 짚고, 그 등록증과 함께 내요", async () => {
  sessionStorage.setItem("gongzzang:business-certificate", "d");
  await start("business");
  expect(await screen.findByText(T.values.title)).toBeTruthy();
  expect(screen.getAllByText(T.values.unsure)).toHaveLength(1);
  // 줄을 누르면 그 칸이 열리고, 확인하면 짚던 말이 없어져요.
  press(new RegExp(T.field.address));
  fireEvent.change(await screen.findByRole("textbox", { name: T.field.address }), {
    target: { value: "예시로 99, 3층" },
  });
  press(T.values.done);
  await waitFor(() => expect(screen.queryByText(T.values.unsure)).toBeNull());
  press(T.values.same);

  await pick(T.who.self);
  press(T.who.submit);
  expect(await screen.findByText(T.answer.checking.title)).toBeTruthy();
  expect(sent("POST /me/claims")).toEqual([
    {
      kind: "business",
      registration_number: "9999900001",
      trade_name: "합성 상회",
      representative_name: "합성대표",
      opened_on: "2020-01-02",
      address: "예시로 99, 3층",
      sector: "제조업",
      item: "금속 가공",
      certificate_id: "d",
    },
  ]);
  // 낸 등록증은 다음 인증에 다시 쓰지 않아요.
  expect(sessionStorage.length).toBe(0);
});

it("사진이 없으면 모든 칸을 직접 적고, 빈 칸이 있으면 넘어가지 않아요", async () => {
  await start("business");
  press(T.certificate.byHand);
  expect(await screen.findByText(T.values.writeTitle)).toBeTruthy();
  expect(screen.getAllByRole("textbox").length).toBeGreaterThanOrEqual(6);
  press(T.values.next);
  expect((await screen.findAllByText(T.values.asWritten)).length).toBeGreaterThan(0);
  expect(screen.queryByText(T.who.title)).toBeNull();
});

it("법인의 번호를 적으면 법인등록번호도 묻고, 비우면 어디에 있는지 말해요", async () => {
  sessionStorage.setItem("gongzzang:business-certificate", "d");
  await start("business");
  await screen.findByText(T.values.title);
  press(new RegExp(T.field.registration_number));
  fireEvent.change(await screen.findByRole("textbox", { name: T.field.registration_number }), {
    target: { value: "999-81-00001" },
  });
  const number = await screen.findByRole("textbox", {
    name: T.field.corporate_registration_number,
  });
  press(T.values.same);
  expect(await screen.findByText(T.values.corporateNumber)).toBeTruthy();
  expect(screen.queryByText(T.who.title)).toBeNull();
  fireEvent.change(number, { target: { value: "110111-1234569" } });
  press(T.values.same);
  expect(await screen.findByText(T.who.title)).toBeTruthy();
});

it("직원은 서류 두 장과 확인이 있어야 내고, 다시 낼 때 같은 파일을 또 올리지 않아요", async () => {
  answer = () => Response.json({ status: 503, code: "unavailable" }, { status: 503 });
  await toPerson();
  await pick(T.who.agent);
  press(T.who.submit);
  expect(await screen.findByText(T.paper.power_of_attorney.check)).toBeTruthy();
  expect(sent("POST /me/claims")).toEqual([]);

  const files = document.querySelectorAll('input[type="file"]');
  for (const input of files) {
    const file = new File(["%PDF-1.7"], "paper.pdf", { type: "application/pdf" });
    fireEvent.change(input, { target: { files: [file] } });
  }
  // 두 장을 잇달아 골라도 앞의 것이 남아요.
  expect(await screen.findAllByText("paper.pdf")).toHaveLength(2);
  fireEvent.click(screen.getByRole("checkbox"));
  press(T.who.submit);
  expect(await screen.findByText(T.failed)).toBeTruthy();
  answer = () => Response.json(claimed("waiting"));
  press(T.who.submit);
  expect(await screen.findByText(T.answer.waiting.title)).toBeTruthy();
  expect(uploads).toBe(2);
  expect(sent("POST /me/claims").at(-1)).toMatchObject({
    delegated: { power_of_attorney_id: "paper-1", seal_certificate_id: "paper-2" },
  });
});

it("등록증 그대로 냈는데 국세청이 다르다고 하면 고치라고 하지 않고 문의로 보내요", async () => {
  answer = () =>
    Response.json(
      claimed("refused", "check_values", {
        differing_fields: ["registration_number", "opened_on", "representative"],
      }),
    );
  await toPerson();
  await pick(T.who.self);
  press(T.who.submit);
  expect(await screen.findByText(T.differs.same.title)).toBeTruthy();
  expect(screen.queryByRole("textbox")).toBeNull();
  // 문의할 주소가 아직 없으면 문의하라고 말하지 않아요.
  expect(screen.getByText(T.differs.same.noInquiry)).toBeTruthy();
});

it("본점 번호로 합쳐진 번호는 어느 번호인지 말해요", async () => {
  answer = () => Response.json(claimed("refused", "claim_head_office"));
  await toPerson();
  await pick(T.who.self);
  press(T.who.submit);
  expect(await screen.findByText(/사업자번호\(\d{3}-\d{2}-\d{5}\)는 국세청에서/)).toBeTruthy();
  cleanup();

  // 나중에 다시 열면 번호를 모르니 빈 괄호를 그리지 않아요.
  claims = [claimed("refused", "claim_head_office")];
  show(<Verify more={false} />);
  expect(await screen.findByText(/사업자번호는 국세청에서/)).toBeTruthy();
});

it("상호만 다르면 그 칸만 열고, 고치면 바로 다시 내요", async () => {
  answer = () =>
    Response.json(claimed("refused", "check_values", { differing_fields: ["trade_name"] }));
  await toPerson();
  await pick(T.who.self);
  press(T.who.submit);
  expect(await screen.findByText(T.differs.record.title)).toBeTruthy();
  const [field, ...others] = screen.getAllByRole("textbox");
  expect(others).toEqual([]);
  fireEvent.change(field as HTMLElement, { target: { value: "합성 상사" } });
  answer = () => Response.json(claimed("joined"));
  press(T.differs.submit);
  await waitFor(() => expect(router.push).toHaveBeenCalledWith("/me/business/o"));
  expect(sent("POST /me/claims").at(-1)).toMatchObject({ trade_name: "합성 상사" });
});

it("중개사무소는 번호와 이름만 내고, 명부에 없으면 저절로 된다고 말해요", async () => {
  answer = () => Response.json(claimed("checking", null, { kind: "brokerage" }));
  await start("brokerage");
  fireEvent.change(await screen.findByRole("textbox", { name: T.office.number }), {
    target: { value: " 99999-2026-00001 " },
  });
  fireEvent.change(screen.getByRole("textbox", { name: T.office.name }), {
    target: { value: "합성대표" },
  });
  press(T.office.submit);
  expect(await screen.findByText(T.answer.unlisted.title)).toBeTruthy();
  expect(sent("POST /me/claims")).toEqual([
    {
      kind: "brokerage",
      registration_number: "99999-2026-00001",
      representative_name: "합성대표",
    },
  ]);
  press(new RegExp(T.answer.fixNumber));
  expect(await screen.findByRole("textbox", { name: T.office.number })).toBeTruthy();
});

it("국세청이 답하지 않으면 받아 뒀다고 말하고, 고쳐 내면 받아 둔 것을 대신해요", async () => {
  const silent = claimed("checking", null, { tax_office_silent: true });
  answer = () => Response.json(silent);
  await toPerson();
  await pick(T.who.self);
  press(T.who.submit);
  expect(await screen.findByText(T.answer.silent.title)).toBeTruthy();

  // 방금 적은 값이 그대로 있어요.
  press(new RegExp(T.answer.fixValues));
  await screen.findByText(T.values.title);
  press(T.values.same);
  await pick(T.who.self);
  press(T.who.submit);
  await waitFor(() => expect(sent("POST /me/claims")).toHaveLength(2));
  expect(sent("POST /me/claims")[0]).not.toHaveProperty("instead_of");
  expect(sent("POST /me/claims")[1]).toMatchObject({ instead_of: silent.claim_id });
});

it("받아 둔 인증은 하루가 지나 직원이 봐도 늦다고 하지 않고, 한 번 묻고 거둬요", async () => {
  const silent = claimed("waiting", null, {
    tax_office_silent: true,
    claimed_at: new Date(Date.now() - 25 * 3_600_000).toISOString(),
  });
  claims = [silent];
  show(<Verify more={false} />);
  expect(await screen.findByText(T.answer.silent.title)).toBeTruthy();
  // 다시 들어왔으면 적은 값이 없어 등록증부터예요.
  expect(screen.getByText(T.answer.fixValuesNote)).toBeTruthy();

  press(new RegExp(T.answer.withdraw));
  press(T.answer.askWithdraw.stay);
  expect(sent(`DELETE /me/claims/${silent.claim_id}`)).toHaveLength(0);
  press(new RegExp(T.answer.withdraw));
  press(T.answer.askWithdraw.yes);
  await waitFor(() => expect(router.push).toHaveBeenCalledWith(ROUTES.me.index));
  expect(sent(`DELETE /me/claims/${silent.claim_id}`)).toHaveLength(1);
});

it("거두는 사이에 정해졌으면 그 답을 보여요", async () => {
  const silent = claimed("checking", null, { tax_office_silent: true });
  claims = [silent];
  withdrawn = () => {
    claims = [{ ...claimed("refused", "contact_us"), claim_id: silent.claim_id }];
    return refusal(409, "already_decided");
  };
  show(<Verify more={false} />);
  await screen.findByText(T.answer.silent.title);
  press(new RegExp(T.answer.withdraw));
  press(T.answer.askWithdraw.yes);
  expect(await screen.findByText(T.answer.contact_us.title)).toBeTruthy();
  expect(router.push).not.toHaveBeenCalled();
});

it("주소 확인이 30분 넘게 끝나지 않으면 늦다고 말하고 물어볼 곳을 보여요", async () => {
  const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
  claims = [claimed("checking", null, { claimed_at: ago(29) })];
  show(<Verify more={false} />, { inquiry: "ask@example.invalid" });
  expect(await screen.findByText(T.answer.checking.title)).toBeTruthy();
  expect(screen.queryByText("ask@example.invalid")).toBeNull();
  cleanup();

  claims = [claimed("checking", null, { claimed_at: ago(31) })];
  show(<Verify more={false} />, { inquiry: "ask@example.invalid" });
  expect(await screen.findByText(T.answer.late.title)).toBeTruthy();
  expect(screen.getByText("ask@example.invalid")).toBeTruthy();
});

it("하던 인증이 있으면 어느 쪽인지 다시 묻지 않고, 소속이 있으면 그 소속으로 가요", async () => {
  claims = [claimed("waiting", "retake_certificate", { being_checked: "certificate" })];
  show(<Verify more={false} />);
  expect(await screen.findByText(T.answer.waiting.certificate)).toBeTruthy();
  expect(screen.getByRole("button", { name: new RegExp(T.answer.clearer) })).toBeTruthy();
  expect(screen.queryByText(T.which.title)).toBeNull();
  cleanup();

  claims = [];
  memberships = [member("business")];
  show(<Verify more={false} />);
  await waitFor(() => expect(router.replace).toHaveBeenCalledWith("/me/business/o"));
  cleanup();

  // 다른 사업자도 인증할 때는 어느 쪽인지 묻지 않아요: 사무소와 함께 있을 수 없어요. 알림이 보내는 주소 그대로 열어요.
  const { pathname, searchParams } = new URL(ROUTES.me.anotherBusiness, "https://example.invalid");
  expect(pathname).toBe("/me/business");
  show(await BusinessPage({ searchParams: Promise.resolve(Object.fromEntries(searchParams)) }));
  expect(await screen.findByText(T.certificate.title)).toBeTruthy();
});

it.each([
  ["retake_certificate", "certificate"],
  ["use_its_certificate", "certificate"],
  ["show_all_representatives", "certificate"],
  ["check_values", "certificate"],
  ["claim_brokerage", "office"],
  ["ask_for_invite", "close"],
  ["wait_until_open", "inquiry"],
  ["claim_head_office", "certificate"],
  ["verify_again", "identity"],
  ["leave_first", "organization"],
  ["contact_us", "inquiry"],
] as const)("전에 받지 않은 인증(%s)은 할 일 하나를 말해요", async (step, way) => {
  claims = [claimed("refused", step)];
  show(<Verify more={false} />, { inquiry: "help@example.invalid" });
  expect(await screen.findByText(T.answer[step].title)).toBeTruthy();
  // 판 머리의 X 도 이름이 「닫기」예요.
  expect(screen.getAllByRole("button", { name: T.answer.to[way] })).toHaveLength(
    way === "close" ? 2 : 1,
  );
  // 문의하기는 어느 때나 한 곳에 있어요.
  expect(screen.queryAllByRole("link", { name: new RegExp(T.answer.inquiry) })).toHaveLength(
    way === "inquiry" ? 0 : 1,
  );
});

it("문의할 주소가 아직 없으면 문의하기를 그리지 않아요", async () => {
  claims = [claimed("refused", "contact_us")];
  show(<Verify more={false} />);
  expect(await screen.findByText(T.answer.contact_us.title)).toBeTruthy();
  expect(screen.queryByText(T.answer.inquiry)).toBeNull();
  expect(screen.getAllByRole("button", { name: T.answer.to.close })).toHaveLength(2);
});

it("이 화면이 아직 모르는 답이 와도 할 일이 있어요", async () => {
  claims = [claimed("refused", "brand_new")];
  show(<Verify more={false} />, { inquiry: "help@example.invalid" });
  expect(await screen.findByText(T.answer.contact_us.title)).toBeTruthy();
  cleanup();
  claims = [claimed("waiting", null, { being_checked: "brand_new" })];
  show(<Verify more={false} />);
  expect(await screen.findByText(T.answer.waiting.title)).toBeTruthy();
});

it("파일의 크기와 형식, 몇 달 안에 뗀 것인지는 서버가 준 대로 말해요", async () => {
  const member = { claim_papers: ASKED };
  show(<Verify more={false} />, { member });
  await pick(T.which.business);
  press(T.which.next);
  expect(await screen.findByText("사진이나 PDF, 7MB까지")).toBeTruthy();
  expect(document.querySelector('input[type="file"]')?.getAttribute("accept")).toMatch(
    /^image\/png/,
  );
  cleanup();
  claims = [claimed("refused", "replace_seal_certificate")];
  show(<Verify more={false} />, { member });
  expect(await screen.findByText("5개월 안에 뗀 대표의 인감증명서가 필요해요.")).toBeTruthy();
  expect(screen.getByText("5개월 안에 뗀 것")).toBeTruthy();
});

it("맞지 않았던 서류는 그 자리에서 그것만 다시 보내요", async () => {
  const claim_id = "c";
  claims = [claimed("refused", "replace_seal_certificate", { claim_id })];
  show(<Verify more={false} />);
  expect(await screen.findByText(T.answer.replace_seal_certificate.title)).toBeTruthy();
  press(T.answer.sendPaper);
  expect(await screen.findByText(T.paper.seal_certificate.check)).toBeTruthy();
  const file = new File(["%PDF-1.7"], "seal.pdf", { type: "application/pdf" });
  fireEvent.change(document.querySelector('input[type="file"]') as HTMLElement, {
    target: { files: [file] },
  });
  expect(await screen.findByText("seal.pdf")).toBeTruthy();
  fireEvent.click(screen.getByRole("checkbox"));
  claims = [claimed("waiting", null, { claim_id })];
  press(T.answer.sendPaper);
  expect(await screen.findByText(T.answer.waiting.title)).toBeTruthy();
  expect(sent("POST /me/claims/c/papers")).toEqual([{ seal_certificate_id: "paper-1" }]);
});

it("열리지 않는 등록증은 올리지 않고 바로 말하고, 다시 고르면 올려요", async () => {
  openPhotos();
  await start("business");
  await screen.findByText(T.certificate.title);
  const choose = (file: File) =>
    fireEvent.change(document.querySelector('input[type="file"]') as Element, {
      target: { files: [file] },
    });
  choose(notPhoto("등록증.jpg"));
  expect((await screen.findByRole("alert")).textContent).toBe(
    words.organization.refused.unreadable,
  );
  expect(uploads).toBe(0);
  choose(new File(["photo"], "등록증.jpg", { type: "image/jpeg" }));
  await waitFor(() => expect(uploads).toBe(1));
});

it("거절된 서류는 그 칸이 말해요: 인증하지 못했다는 말이 아니에요", async () => {
  await toPerson();
  await pick(T.who.agent);
  const inputs = document.querySelectorAll('input[type="file"]');
  refuse = 413;
  for (const [at, name] of ["power.pdf", "seal.pdf"].entries()) {
    fireEvent.change(inputs[at] as Element, { target: { files: [new File(["%PDF-1.7"], name)] } });
    await screen.findByText(name);
  }
  fireEvent.click(screen.getByRole("checkbox"));
  press(T.who.submit);
  expect((await screen.findByRole("alert")).textContent).toBe(words.organization.refused.too_large);
  expect(screen.queryByText("power.pdf")).toBeNull();
  expect(screen.getByText("seal.pdf")).toBeTruthy();
  expect(screen.queryByText(T.failed)).toBeNull();
  expect(sent("POST /me/claims")).toEqual([]);
});
