import { PlatformError } from "@perfectory/platform";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { Toaster } from "sonner";
import { describe, expect, it, vi } from "vitest";
import { PhotoManager } from "@/components/listings/photo-manager";
import messages from "@/lib/i18n/ko.json";

const uploadPhoto = vi.fn();
vi.mock("@/lib/listings/photos", () => ({ uploadPhoto: () => uploadPhoto() }));

describe("a photo that is not taken", () => {
  it.each([
    [{ code: "photo_type", detail: "합성 까닭: 사진 형식" }, "합성 까닭: 사진 형식", "a.jpg"],
    // One no service said why of.
    [{}, "b.jpg 을(를) 올리지 못했어요", "b.jpg"],
  ])("says why in the platform's words (%o)", async (data, says, name) => {
    uploadPhoto.mockRejectedValueOnce(new PlatformError(422, undefined, data));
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
