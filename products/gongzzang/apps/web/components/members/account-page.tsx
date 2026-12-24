import { actionConsentTerms } from "@perfectory/platform/member";
import { getTranslations } from "next-intl/server";
import { parseConsentAction } from "@/lib/members/membership";
import { openClient } from "@/lib/platform/server";
import { AccountForm } from "./account-form";
import { IdentityGate } from "./identity-gate";
import { Inquiry } from "./inquiry";

/** 본인인증으로 로그인할 이메일과 비밀번호를 정하는 화면. 가입이면 그 약관을 먼저 물어요. */
export async function AccountPage({
  joining,
}: {
  readonly joining: boolean;
}): Promise<React.ReactElement> {
  const t = await getTranslations(joining ? "account.join" : "account.find");
  const tAccount = await getTranslations("account");
  const terms = await actionConsentTerms({ client: openClient(), path: { action: "membership" } })
    .then(({ data }) => parseConsentAction(data))
    .catch(() => null);
  return (
    <main className="mx-auto flex min-h-screen max-w-md flex-col justify-center gap-6 p-8">
      <header>
        <h1 className="text-display-md font-semibold text-ink">{t("title")}</h1>
        <p className="mt-2 text-body-sm text-muted">{t("description")}</p>
      </header>
      {terms ? (
        <IdentityGate ready={terms.identity_ready}>
          <AccountForm terms={joining ? terms : null} />
        </IdentityGate>
      ) : (
        <p role="alert" className="text-sm text-error">
          {tAccount("error")}
        </p>
      )}
      <Inquiry />
    </main>
  );
}
