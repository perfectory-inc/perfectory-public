"use client";

/**
 * The listing form: a member's new draft, or an edit of their listing's newest version, on the platform listing
 * service, in the listing contract's fields and with its photos.
 *
 * react-hook-form + zod (`createListingSchema`) give quick feedback, the deal's amounts included; the platform is the
 * judge, and its refusal (`{ detail }`) shows as a toast.
 */

import { Button, Input, Label } from "@gongzzang/ui";
import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isHTTPError } from "ky";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";
import { type UseFormRegister, useForm } from "react-hook-form";
import { toast } from "sonner";
import { type ListingPhoto, PhotoManager } from "@/components/listings/photo-manager";
import { ReadsFailed } from "@/components/load-failed";
import {
  createListing,
  editListing,
  type Lister,
  type NewestListing,
  newestListingKey,
} from "@/lib/listings/mutations";
import {
  ASSET_TYPES,
  CATEGORIES,
  type CreateListingFormValues,
  createListingSchema,
  DEAL_AMOUNTS,
  DEAL_TYPES,
  listingFormValues,
  VISIBILITIES,
} from "@/lib/listings/schema";
import { BROKERAGES_QUERY_KEY, fetchMyBrokerages } from "@/lib/members/brokerages";
import {
  BUSINESSES_QUERY_KEY,
  fetchMyBusinesses,
  formatBusinessNo,
} from "@/lib/members/businesses";
import { ROUTES } from "@/lib/routes";

const SELECT_CLASS =
  "flex h-10 w-full rounded-[var(--radius-md)] border border-[var(--color-hairline)] bg-[var(--color-canvas)] px-3.5";

function nullableNumber(value: unknown): number | null {
  return value === "" || value === null || Number.isNaN(value) ? null : Number(value);
}

function stringProperty(
  body: unknown,
  key: "title" | "detail" | "reason" | "until",
): string | null {
  if (typeof body !== "object" || body === null || !(key in body)) return null;
  const value = (body as Record<string, unknown>)[key];
  return typeof value === "string" ? value : null;
}

/** The platform's reasons a listing may not be put up, each said in our words (`listingForm.refused`). */
const REFUSED = [
  "taken_down",
  "posting_restricted",
  "office_suspended",
  "business_suspended",
  "business_closed",
] as const;
const UNTIL_DAY = new Intl.DateTimeFormat("ko-KR", { dateStyle: "long", timeZone: "Asia/Seoul" });

export async function showCreateListingHttpError(
  error: unknown,
  fallbackTitle: string,
  refused: ReturnType<typeof useTranslations<"listingForm.refused">>,
): Promise<void> {
  if (!isHTTPError(error)) {
    toast.error(fallbackTitle);
    return;
  }
  try {
    const body: unknown = await error.response.json();
    const said = stringProperty(body, "reason");
    const reason = REFUSED.find((known) => known === said);
    if (reason) {
      const until = stringProperty(body, "until");
      toast.error(refused(reason, { until: until ? UNTIL_DAY.format(new Date(until)) : "" }));
      return;
    }
    const title = stringProperty(body, "title") ?? fallbackTitle;
    const detail = stringProperty(body, "detail");
    toast.error(detail ? `${title}: ${detail}` : title);
  } catch {
    toast.error(fallbackTitle);
  }
}

interface SelectFieldProps {
  name: "category" | "asset_type" | "deal_type" | "visibility";
  label: string;
  options: readonly string[];
  optionLabel: (value: string) => string;
  placeholder: string;
  register: UseFormRegister<CreateListingFormValues>;
  error: string | undefined;
}

function SelectField({
  name,
  label,
  options,
  optionLabel,
  placeholder,
  register,
  error,
}: SelectFieldProps) {
  return (
    <div className="space-y-2">
      <Label htmlFor={name}>{label}</Label>
      <select id={name} className={SELECT_CLASS} {...register(name)}>
        <option value="">{placeholder}</option>
        {options.map((value) => (
          <option key={value} value={value}>
            {optionLabel(value)}
          </option>
        ))}
      </select>
      {error ? <p className="text-sm text-red-600">{error}</p> : null}
    </div>
  );
}

/** Who lists a new draft, or why no one can. */
function ListerField({
  listers,
  listerKey,
  onChange,
  loaded,
}: {
  readonly listers: readonly { lister: Lister; label: string }[];
  readonly listerKey: string;
  readonly onChange: (key: string) => void;
  readonly loaded: boolean;
}): React.ReactElement | null {
  const t = useTranslations("listingForm");
  if (listers.length === 0) {
    return loaded ? (
      <p role="alert" className="text-sm text-red-600">
        {t("lister.none")}
      </p>
    ) : null;
  }
  return (
    <div className="space-y-2">
      <Label htmlFor="lister">{t("lister.label")}</Label>
      <select
        id="lister"
        className={SELECT_CLASS}
        value={listerKey}
        onChange={(event) => onChange(event.target.value)}
      >
        {listers.map(({ lister: option, label }) => (
          <option key={`${option.kind}:${option.id}`} value={`${option.kind}:${option.id}`}>
            {label}
          </option>
        ))}
      </select>
    </div>
  );
}

/** The offices and businesses a member may list a new draft by, and the one chosen (the first, till another is). */
function useListers(enabled: boolean) {
  const t = useTranslations("listingForm");
  const brokerages = useQuery({
    queryKey: BROKERAGES_QUERY_KEY,
    queryFn: fetchMyBrokerages,
    enabled,
  });
  const businesses = useQuery({
    queryKey: BUSINESSES_QUERY_KEY,
    queryFn: fetchMyBusinesses,
    enabled,
  });
  const listers: { lister: Lister; label: string }[] = [
    ...(brokerages.data ?? []).map((membership) => ({
      lister: { kind: "brokerage", id: membership.brokerage_id } as const,
      label: t("lister.brokerage"),
    })),
    ...(businesses.data ?? []).map((membership) => ({
      lister: { kind: "business", id: membership.business_id } as const,
      label: t("lister.business", { businessNo: formatBusinessNo(membership.business_no) }),
    })),
  ];
  const [listerKey, setListerKey] = useState("");
  const firstLister = listers[0] ? `${listers[0].lister.kind}:${listers[0].lister.id}` : "";
  useEffect(() => {
    if (listerKey === "" && firstLister !== "") setListerKey(firstLister);
  }, [listerKey, firstLister]);
  const lister = listers.find(
    ({ lister: option }) => `${option.kind}:${option.id}` === listerKey,
  )?.lister;
  const loaded = enabled && brokerages.isSuccess && businesses.isSuccess;
  return { listers, listerKey, setListerKey, lister, loaded, reads: [brokerages, businesses] };
}

interface ListingFormProps {
  /** The listing to edit, as its owner reads it; none for a new draft. */
  held?: NewestListing;
}

export function ListingForm({ held }: ListingFormProps): React.ReactElement {
  const router = useRouter();
  const queryClient = useQueryClient();
  const t = useTranslations("listingForm");
  const tRoot = useTranslations();
  const tField = useTranslations("listings.filter");
  const tValue = useTranslations("listings.values");

  // A zod message is an i18n key (listingForm.errors.*); a missing key shows as the raw key.
  const tErr = (message: string | undefined): string | undefined =>
    message ? tRoot(message) : undefined;

  const {
    register,
    handleSubmit,
    watch,
    formState: { errors, isSubmitting },
  } = useForm<CreateListingFormValues>({
    resolver: zodResolver(createListingSchema),
    defaultValues: held
      ? listingFormValues(held.listing)
      : {
          sale_price_krw: null,
          deposit_krw: null,
          monthly_rent_krw: null,
          price_negotiable: false,
          visibility: "public",
          description: "",
        },
    mode: "onBlur",
  });
  const [photos, setPhotos] = useState<ListingPhoto[]>(
    () => held?.photos.map(({ key, url }) => ({ key, src: url })) ?? [],
  );
  const [uploading, setUploading] = useState(false);
  // A new draft names who lists it; an edit keeps the listing's.
  const { listers, listerKey, setListerKey, lister, loaded, reads } = useListers(!held);

  const dealType = watch("deal_type");
  const amounts: readonly ("sale_price_krw" | "deposit_krw" | "monthly_rent_krw")[] = dealType
    ? DEAL_AMOUNTS[dealType]
    : [];

  const refused = useTranslations("listingForm.refused");
  const mutation = useMutation({
    mutationFn: (values: CreateListingFormValues) => {
      const keys = photos.map((photo) => photo.key);
      if (held) return editListing(held.listing, values, keys);
      if (!lister) throw new Error("no lister");
      return createListing(values, keys, lister);
    },
    onSuccess(data) {
      toast.success(held ? t("editSuccess") : t("submitSuccess", { id: data.listing_id }));
      // The edit page reads the newest version again, its photos' signed addresses fresh.
      void queryClient.invalidateQueries({ queryKey: newestListingKey(data.listing_id) });
      router.push(ROUTES.listings.edit(data.listing_id) as Route);
    },
    onError(error) {
      void showCreateListingHttpError(error, t("submitErrorFallback"), refused);
    },
  });

  return (
    <form
      onSubmit={handleSubmit((values) => mutation.mutate(values))}
      className="space-y-6"
      noValidate
    >
      <ReadsFailed what={t("lister.loadFailed")} reads={reads} />
      {held ? null : (
        <ListerField
          listers={listers}
          listerKey={listerKey}
          onChange={setListerKey}
          loaded={loaded}
        />
      )}

      <div className="space-y-2">
        <Label htmlFor="pnu">{t("labels.pnu")}</Label>
        <Input
          id="pnu"
          inputMode="numeric"
          maxLength={19}
          placeholder="9999900101100010000"
          {...register("pnu")}
        />
        {errors.pnu ? <p className="text-sm text-red-600">{tErr(errors.pnu.message)}</p> : null}
      </div>

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
        <SelectField
          name="category"
          label={tField("category")}
          options={CATEGORIES}
          optionLabel={(value) => tValue(`Category.${value}`)}
          placeholder={t("labels.selectPlaceholder")}
          register={register}
          error={tErr(errors.category?.message)}
        />
        <SelectField
          name="asset_type"
          label={tField("asset_type")}
          options={ASSET_TYPES}
          optionLabel={(value) => tValue(`AssetType.${value}`)}
          placeholder={t("labels.selectPlaceholder")}
          register={register}
          error={tErr(errors.asset_type?.message)}
        />
        <SelectField
          name="deal_type"
          label={tField("deal_type")}
          options={DEAL_TYPES}
          optionLabel={(value) => tValue(`DealType.${value}`)}
          placeholder={t("labels.selectPlaceholder")}
          register={register}
          error={tErr(errors.deal_type?.message)}
        />
      </div>

      {amounts.length > 0 ? (
        <div className="grid grid-cols-2 gap-4">
          {amounts.map((field) => (
            <div key={field} className="space-y-2">
              <Label htmlFor={field}>{t("labels.amount", { field: tField(field) })}</Label>
              <Input
                id={field}
                type="number"
                inputMode="numeric"
                {...register(field, { setValueAs: nullableNumber })}
              />
              {errors[field] ? (
                <p className="text-sm text-red-600">{tErr(errors[field]?.message)}</p>
              ) : null}
            </div>
          ))}
        </div>
      ) : null}

      <SelectField
        name="visibility"
        label={t("labels.visibility")}
        options={VISIBILITIES}
        optionLabel={(value) => tValue(`Visibility.${value}`)}
        placeholder={t("labels.selectPlaceholder")}
        register={register}
        error={tErr(errors.visibility?.message)}
      />

      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" {...register("price_negotiable")} />
        {tValue("PriceNegotiable.true")}
      </label>

      <div className="space-y-2">
        <Label htmlFor="description">{t("labels.description")}</Label>
        <textarea
          id="description"
          rows={6}
          className="flex w-full rounded-[var(--radius-md)] border border-[var(--color-hairline)] bg-[var(--color-canvas)] p-3.5"
          {...register("description")}
        />
      </div>

      <PhotoManager photos={photos} onChange={setPhotos} onBusyChange={setUploading} />

      <Button
        type="submit"
        disabled={uploading || isSubmitting || mutation.isPending || (!held && !lister)}
      >
        {isSubmitting || mutation.isPending
          ? t("submit.pending")
          : held
            ? t("submit.edit")
            : t("submit.idle")}
      </Button>
    </form>
  );
}
