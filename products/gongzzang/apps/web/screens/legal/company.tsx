/** @jsxImportSource @perfectory/ui */
import { InfoList } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { Head } from "../gate/pieces";
import { Inquiry } from "../inquiry";

const ROWS = ["name", "representative", "address", "phone", "business"] as const;

/** 이 사이트를 운영하는 회사. 값은 글 파일에 적고, 아직 비어 있는 줄은 보이지 않아요. */
export function Company(): React.ReactElement {
  const t = useTranslations("legal");
  const known = ROWS.filter((row) => t(`about.${row}.is`));
  return (
    <>
      <Head title={t("company")} description={known.length ? undefined : t("soon")} />
      {known.length > 0 && (
        <InfoList rows={known.map((row) => [t(`about.${row}.label`), t(`about.${row}.is`)])} />
      )}
      <Inquiry />
    </>
  );
}
