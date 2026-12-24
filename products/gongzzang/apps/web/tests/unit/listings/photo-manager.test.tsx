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
    [
      422,
      { reason: "photo_type", most: 52428800 },
      "JPEG, PNG, WebP 사진만 올릴 수 있어요. 휴대폰에서 바로 올리거나 JPG로 저장해서 올려 주세요",
    ],
    [422, { reason: "photo_size", most: 52428800 }, "사진 한 장은 50MB까지 올릴 수 있어요"],
    [
      429,
      { reason: "photos_a_day", most: 5000 },
      "하루에 5,000장까지 올릴 수 있어요. 내일 다시 올려 주세요",
    ],
  ])("says why (%s %o)", async (status, data, says) => {
    uploadPhoto.mockRejectedValueOnce(refusal(status, data));
    const { container } = render(
      <NextIntlClientProvider locale="ko" messages={messages}>
        <PhotoManager photos={[]} onChange={() => {}} onBusyChange={() => {}} />
        <Toaster />
      </NextIntlClientProvider>,
    );

    fireEvent.change(container.querySelector('input[type="file"]') as HTMLInputElement, {
      target: { files: [new File(["x"], "a.jpg", { type: "image/jpeg" })] },
    });

    await waitFor(() => expect(screen.getByText(says)).toBeVisible());
  });
});
