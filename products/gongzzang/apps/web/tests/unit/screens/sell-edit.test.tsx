/** 올린 매물의 물음 하나를 고치는 일과, 소유 확인 서류를 내고 검토를 요청하는 일. */

import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MyListing } from "@/lib/listings/mutations";
import { EditStep } from "@/screens/sell/edit-step";
import { Papers } from "@/screens/sell/papers";
import { held, landAnswer, PNU } from "../../selling";
import { answerPlatform, choose, notPhoto, openPhotos, press, show, words } from "../../show";

const router = vi.hoisted(() => ({ push: vi.fn() }));
vi.mock("next/navigation", () => ({ useRouter: () => router }));
const T = words.sell;

let upload: (tried: number) => Response;
let write: () => Response;
let calls: string[];
let sent: ReturnType<typeof answerPlatform>;

beforeEach(() => {
  vi.clearAllMocks();
  sessionStorage.clear();
  calls = [];
  upload = () => Response.json({ document_id: "d" }, { status: 201 });
  write = () => Response.json(held({ version: 4 }));
  let tried = 0;
  sent = answerPlatform((call) => {
    if (!call.startsWith("GET")) calls.push(call.replace(/\?.*/, ""));
    if (call.startsWith("POST /me/documents")) {
      tried += 1;
      return upload(tried);
    }
    if (call.startsWith("PUT /listings/")) return write();
    if (call.startsWith("POST /listings/")) return Response.json(held({ version: 4 }));
    return landAnswer(call);
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("물음 하나 고치기", () => {
  const amount = () => screen.getByRole("textbox", { name: /^매매가/ });
  const price = (of: MyListing) => {
    show(<EditStep held={of} first="price" />);
    fireEvent.change(amount(), { target: { value: "500000000" } });
    press(T.go.fixed);
  };

  it("고친 것을 저장하고 그 매물로 돌아가요", async () => {
    price(held({}, { publication: "published", revision: "none" }));
    await waitFor(() => expect(router.push).toHaveBeenCalledWith("/me/listings/one"));
    expect(sent("PUT /listings/one")).toEqual([
      expect.objectContaining({ sale_price_krw: 500_000_000 }),
    ]);
    expect(calls).toEqual(["PUT /listings/one"]);
    expect(sessionStorage).toHaveLength(0);
  });

  it("보이던 중개 매물도 저장하면 서버가 바로 내보내서, 올리기를 또 누르지 않아요", async () => {
    price(
      held({ transaction_method: "brokerage" }, { publication: "published", revision: "none" }),
    );
    await waitFor(() => expect(router.push).toHaveBeenCalledWith("/me/listings/one"));
    expect(calls).toEqual(["PUT /listings/one"]);
  });

  it("고친 답 때문에 빠진 것이 생기면 그것만 이어서 물어요", async () => {
    show(<EditStep held={held()} first="kind" />);
    fireEvent.click(screen.getByRole("radio", { name: /^임대/ }));
    press(T.go.fixed);
    expect(await screen.findByRole("heading", { name: T.step.price.lease })).toBeTruthy();
    expect(calls).toEqual([]);
  });

  it.each([
    ["unanswered", "none", true],
    // 고치던 것이 따로 있으면 저장해도 나가지 않아요.
    ["unanswered", "draft", false],
    [null, "none", false],
  ] as const)(
    "안 보이는 이유가 %s, 고친 것이 %s 이면 저장하기 전에 다시 보인다고 말해요: %s",
    (hidden, revision, said) => {
      show(
        <EditStep held={held({}, { publication: "published", revision, hidden })} first="price" />,
      );
      expect(screen.queryByText(T.shownAgain) !== null).toBe(said);
    },
  );

  it("못 저장하면 적은 것이 남아요", async () => {
    write = () => Response.json({ code: "x", detail: "합성: 저장 안 됨" }, { status: 503 });
    price(held());
    expect(await screen.findByText("합성: 저장 안 됨")).toBeTruthy();
    cleanup();
    show(<EditStep held={held()} first="price" />);
    expect(amount()).toHaveProperty("value", expect.stringContaining("500,000,000"));
  });
});

describe("중개 매물이 꼭 말할 것", () => {
  const F = words.listings;
  const MISSING = ["move_in_type", "spaces[0].facilities.directions"].map((field) => ({
    field,
    detail: "합성",
  }));
  const factory = (listing: object = {}, state: object = {}) =>
    held(
      {
        category: "factory",
        transaction_method: "brokerage",
        spaces: [{ pnu: PNU, building_register_key: "99999-1", facilities: { toilet_count: 1 } }],
        ...listing,
      },
      { publication: "published", revision: "none", missing: MISSING, ...state },
    );
  const fill = () => {
    choose(T.terms.moveIn, F.values.MoveInType.immediate);
    choose(F.fields.directions, F.values.directions.south);
  };

  it("전부터 빠진 매물도 값은 그대로 고쳐요", async () => {
    show(<EditStep held={factory()} first="price" />);
    fireEvent.change(screen.getByRole("textbox", { name: /^매매가/ }), {
      target: { value: "500000000" },
    });
    press(T.go.fixed);
    await waitFor(() => expect(calls).toEqual(["PUT /listings/one"]));
  });

  it("아직 내놓고 있는지 물은 매물은 빠진 것을 채운 저장 하나가 답이에요", async () => {
    show(<EditStep held={factory({}, { asked_at: "2026-12-24T00:00:00Z" })} first="advertised" />);
    await screen.findByRole("textbox", { name: /^화장실/ });
    press(T.manage.still.yes);
    expect(await screen.findByText(T.lacks.directions)).toBeTruthy();
    expect(calls).toEqual([]);
    fill();
    press(T.manage.still.yes);
    await waitFor(() => expect(router.push).toHaveBeenCalledWith("/me/listings/one"));
    expect(calls).toEqual(["PUT /listings/one"]);
    expect(sent("PUT /listings/one")).toEqual([
      expect.objectContaining({
        move_in_type: "immediate",
        spaces: [
          expect.objectContaining({ facilities: { directions: ["south"], toilet_count: 1 } }),
        ],
      }),
    ]);
  });

  it("직거래 매물은 채우고 나면 맡기러 돌아가고, 위반건축물은 묻지 않아요", async () => {
    show(<EditStep held={factory({ transaction_method: "direct" })} first="advertised" />);
    fill();
    expect(screen.queryByRole("checkbox", { name: T.advertised.violation })).toBeNull();
    press(T.go.fixed);
    await waitFor(() => expect(router.push).toHaveBeenCalledWith("/me/agent?listing=one"));
  });

  it("서버가 빠졌다고 하면 무엇인지 말하고 그 물음으로 데려가요", async () => {
    write = () =>
      Response.json({ code: "missing", detail: "합성", violations: MISSING }, { status: 422 });
    show(<EditStep held={factory({}, { missing: [] })} first="text" />);
    // 다른 창에서 지운 매물처럼, 읽은 뒤에 빠졌어요.
    press(T.go.fixed);
    expect(await screen.findByRole("heading", { name: T.step.advertised })).toBeTruthy();
  });
});

describe("소유 확인 서류", () => {
  const file = (name: string) => new File(["%PDF-1.7"], name, { type: "application/pdf" });
  const choose = (file: File, at = 0) =>
    fireEvent.change(document.querySelectorAll('input[type="file"]')[at] as Element, {
      target: { files: [file] },
    });
  const pick = async (...names: string[]) => {
    names.forEach((name, at) => {
      choose(file(name), at);
    });
    for (const name of names) await screen.findByText(name);
  };
  const UNREADABLE = words.organization.refused.unreadable;
  const SUBMIT = "POST /listings/one/submit";
  const UPLOAD = "POST /me/documents";

  it("등기부가 없으면 보내지 않고 무엇을 할지 말해요", async () => {
    show(<Papers held={held()} />);
    press(T.papers.submit);
    // 물음의 제목과 같은 말이 칸 아래에도 나와요.
    expect(await screen.findAllByText(T.papers.title_deed.check)).toHaveLength(3);
    expect(calls).toEqual([]);
  });

  it("다른 소유자가 있으면 위임장과 인감증명서와 확인까지 있어야 내요", async () => {
    show(<Papers held={held()} />);
    await pick("deed.pdf");
    fireEvent.click(screen.getByRole("checkbox", { name: new RegExp(T.papers.others) }));
    press(T.papers.submit);
    expect(await screen.findByText(T.papers.power_of_attorney.check)).toBeTruthy();
    expect(calls).toEqual([]);
    await pick("deed.pdf", "power.pdf", "seal.pdf");
    fireEvent.click(screen.getAllByRole("checkbox").at(-1) as Element);
    press(T.papers.submit);
    await waitFor(() => expect(calls).toEqual([UPLOAD, UPLOAD, UPLOAD, SUBMIT]));
  });

  it("갓 올린 매물을 회원 서비스가 아직 모르면 기다렸다 다시 올려요", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    upload = (tried) =>
      tried < 3
        ? Response.json({ code: "listing", detail: "합성: 내 매물이 아니에요" }, { status: 422 })
        : Response.json({ document_id: "d" }, { status: 201 });
    show(<Papers held={held()} />);
    await pick("deed.pdf");
    press(T.papers.submit);
    await vi.advanceTimersByTimeAsync(5_000);
    await waitFor(() => expect(calls).toEqual([UPLOAD, UPLOAD, UPLOAD, SUBMIT]));
  });

  it("검토 요청만 못 했으면, 다시 누를 때 같은 서류를 또 올리지 않아요", async () => {
    let refused = true;
    const answered = globalThis.fetch;
    vi.stubGlobal("fetch", (address: string, init: RequestInit = {}) => {
      if (refused && String(address).endsWith("/submit")) {
        refused = false;
        return Promise.resolve(
          Response.json({ code: "x", detail: "합성: 잠시 뒤에" }, { status: 503 }),
        );
      }
      return answered(address, init);
    });
    show(<Papers held={held()} />);
    await pick("deed.pdf");
    press(T.papers.submit);
    expect(await screen.findByText("합성: 잠시 뒤에")).toBeTruthy();
    press(T.papers.submit);
    await waitFor(() => expect(calls).toEqual([UPLOAD, SUBMIT]));
  });

  it("돌려보낸 매물은 같은 내용의 새 판을 만들어 보내요", async () => {
    show(<Papers held={held({}, { revision: "rejected" })} />);
    await pick("deed.pdf");
    press(T.papers.submit);
    await waitFor(() => expect(calls).toEqual([UPLOAD, "PUT /listings/one", SUBMIT]));
  });

  it("열리지 않는 파일은 고른 자리에서 말하고, 앞서 고른 것도 대신 내지 않아요", async () => {
    openPhotos();
    show(<Papers held={held()} />);
    await pick("deed.pdf");
    for (const wrong of [notPhoto("deed.jpg"), new File([], "deed.pdf")]) {
      choose(wrong);
      expect((await screen.findByRole("alert")).textContent).toBe(UNREADABLE);
      expect(screen.queryByText(wrong.name)).toBeNull();
      press(T.papers.submit);
      expect(screen.getByRole("alert").textContent).toBe(UNREADABLE);
    }
    expect(calls).toEqual([]);
    // 이름은 사진이어도 PDF 이면 열려요.
    choose(new File(["%PDF-1.7"], "scan.jpg", { type: "image/jpeg" }));
    expect(await screen.findByText("scan.jpg")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    press(T.papers.submit);
    await waitFor(() => expect(calls).toEqual([UPLOAD, SUBMIT]));
  });

  it("서류 하나가 거절되면 그 칸이 말하고, 그것만 다시 골라 보내요", async () => {
    // 암호를 묻는 PDF 는 보낸 뒤에야 알아요.
    upload = (tried) =>
      tried === 2
        ? Response.json({ status: 422, code: "unreadable" }, { status: 422 })
        : Response.json({ document_id: "d" }, { status: 201 });
    show(<Papers held={held()} />);
    fireEvent.click(screen.getByRole("checkbox", { name: new RegExp(T.papers.others) }));
    await pick("deed.pdf", "power.pdf", "seal.pdf");
    fireEvent.click(screen.getAllByRole("checkbox").at(-1) as Element);
    press(T.papers.submit);
    // 말하는 곳은 그 칸 하나예요. 올린 표시도 그 칸만 거둬요.
    expect((await screen.findByRole("alert")).textContent).toBe(UNREADABLE);
    const field = screen.getByRole("button", { name: new RegExp(T.papers.power_of_attorney.name) });
    expect(document.activeElement).toBe(field);
    expect(field.getAttribute("aria-describedby")).toBe(screen.getByRole("alert").id);
    expect(screen.queryByText("power.pdf")).toBeNull();
    expect(screen.getByText("deed.pdf")).toBeTruthy();
    expect(screen.getByText("seal.pdf")).toBeTruthy();
    // 같은 파일을 그대로 다시 보내지는 않아요.
    press(T.papers.submit);
    expect(calls).toEqual([UPLOAD, UPLOAD]);
    choose(file("power-2.pdf"), 1);
    expect(await screen.findByText("power-2.pdf")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    press(T.papers.submit);
    await waitFor(() => expect(calls).toEqual([UPLOAD, UPLOAD, UPLOAD, UPLOAD, SUBMIT]));
  });

  it("서류를 못 보내면 인증이 아니라 서류를 못 보냈다고 말해요", async () => {
    upload = () => Response.json({ status: 503, code: "unavailable" }, { status: 503 });
    show(<Papers held={held()} />);
    await pick("deed.pdf");
    press(T.papers.submit);
    expect(await screen.findByText(words.organization.paper.notSent)).toBeTruthy();
  });

  it("보낸 뒤에는 할 일이 없다고 말하고, 서류를 다시 묻지 않아요", async () => {
    show(<Papers held={held({}, { revision: "in_review" })} />);
    expect(await screen.findByRole("heading", { name: T.papers.sent })).toBeTruthy();
    expect(document.querySelector('input[type="file"]')).toBeNull();
    press(T.papers.mine);
    expect(router.push).toHaveBeenCalledWith("/me/listings");
  });

  it("아직 안 적은 것이 있으면 그것부터예요", async () => {
    show(<Papers held={held({ sale_price_krw: undefined })} />);
    expect(await screen.findByText(T.papers.lacking)).toBeTruthy();
    press(T.papers.fill);
    expect(router.push).toHaveBeenCalledWith("/me/listings/one?edit=price");
  });
});
