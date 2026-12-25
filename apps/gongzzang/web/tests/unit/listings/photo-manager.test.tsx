import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { HTTPError } from "ky";
import { NextIntlClientProvider } from "next-intl";
import { Toaster } from "sonner";
import { describe, expect, it, vi } from "vitest";
import { PhotoManager } from "@/components/listings/photo-manager";
import messages from "@/lib/i18n/ko.json";

const uploadPhoto = vi.fn();
vi.mock("@/lib/listings/photos", () => ({ uploadPhoto: () => uploadPhoto() }));

function refusal(status: number, data: unknown): HTTPError {
  const error = new HTTPError(
    new Response(null, { status }),
    new Request("https://web.example.test/api/proxy/listings/photos"),
    {} as ConstructorParameters<typeof HTTPError>[2],
  );
  error.data = data;
  return error;
}

describe("a photo that is not taken", () => {
  it.each([
    [{ code: "photo_type", detail: "합성 까닭: 사진 형식" }, "합성 까닭: 사진 형식", "a.jpg"],
    // One no service said why of.
    [{}, "b.jpg 을(를) 올리지 못했어요", "b.jpg"],
  ])("says why in the platform's words (%o)", async (data, says, name) => {
    uploadPhoto.mockRejectedValueOnce(refusal(422, data));
    const { container } = render(
      <NextIntlClientProvider locale="ko" messages={messages}>
        <PhotoManager photos={[]} onChange={() => {}} onBusyChange={() => {}} />
        <Toaster />
      </NextIntlClientProvider>,
    );

    fireEvent.change(container.querySelector('input[type="file"]') as HTMLInputElement, {
      target: { files: [new File(["x"], name, { type: "image/jpeg" })] },
    });

    await waitFor(() => expect(screen.getByText(says)).toBeVisible());
  });
});
