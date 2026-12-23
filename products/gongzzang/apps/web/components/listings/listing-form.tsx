"use client";

/**
 * The listing form: a member's new draft, or an edit of their listing's newest version, on the platform listing
 * service, in the listing contract's fields and with its photos.
 *
 * react-hook-form + zod (`createListingSchema`) give quick feedback, the deal's amounts included; the platform is the
 * judge, and what it refused stays written by the button.
 */

import { Button, Checkbox, Field, NativeSelect, ReadsFailed, Textarea } from "@gongzzang/ui";
import { zodResolver } from "@hookform/resolvers/zod";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isHTTPError } from "ky";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useState } from "react";
import { Controller, type UseFormRegister, useForm } from "react-hook-form";
import { toast } from "sonner";
import { AmountInput } from "@/components/listings/amount-input";
import { ParcelsField } from "@/components/listings/parcels-field";
import { type ListingPhoto, PhotoManager } from "@/components/listings/photo-manager";
import { formatPriceKrw } from "@/lib/listings/format";
import {
  createListing,
  editListing,
  type Lister,
  type NewestListing,
  newestListingKey,
} from "@/lib/listings/mutations";
import {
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

/** Why the platform refused a listing's write, in our words; `fallback` for any reason we have none for. */
export async function listingRefusal(
  error: unknown,
  fallback: string,
  refused: ReturnType<typeof useTranslations<"listingForm.refused">>,
): Promise<string> {
  if (!isHTTPError(error)) return fallback;
  try {
    const body: unknown = await error.response.json();
    const said = stringProperty(body, "reason");
    const reason = REFUSED.find((known) => known === said);
    if (reason) {
      const until = stringProperty(body, "until");
      return refused(reason, { until: until ? UNTIL_DAY.format(new Date(until)) : "" });
    }
  } catch {
    // Not an answer of ours: the fallback says it.
  }
  // Any other reason is written for us, in English.
  return fallback;
}

interface SelectFieldProps {
  name: "category" | "deal_type" | "visibility";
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
    <Field id={name} label={label} error={error}>
      {(control) => (
        <NativeSelect {...control} {...register(name)}>
          <option value="">{placeholder}</option>
          {options.map((value) => (
            <option key={value} value={value}>
              {optionLabel(value)}
            </option>
          ))}
        </NativeSelect>
      )}
    </Field>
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
      <p role="alert" className="text-sm text-error">
        {t("lister.none")}
      </p>
    ) : null;
  }
  return (
    <Field id="lister" label={t("lister.label")}>
      {(control) => (
        <NativeSelect
          {...control}
          value={listerKey}
          onChange={(event) => onChange(event.target.value)}
        >
          {listers.map(({ lister: option, label }) => (
            <option key={`${option.kind}:${option.id}`} value={`${option.kind}:${option.id}`}>
              {label}
            </option>
          ))}
        </NativeSelect>
      )}
    </Field>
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
    control: form,
    register,
    handleSubmit,
    watch,
    formState: { errors, isSubmitting },
  } = useForm<CreateListingFormValues>({
    resolver: zodResolver(createListingSchema),
    defaultValues: held
      ? listingFormValues(held.listing)
      : {
          pnus: [],
          unit_only: false,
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
  const [refusal, setRefusal] = useState<string | null>(null);
  // A new draft names who lists it; an edit keeps the listing's.
  const { listers, listerKey, setListerKey, lister, loaded, reads } = useListers(!held);

  const category = watch("category");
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
      toast.success(t(held ? "editSuccess" : "submitSuccess"));
      // The edit page reads the newest version again, its photos' signed addresses fresh.
      void queryClient.invalidateQueries({ queryKey: newestListingKey(data.listing_id) });
      router.push(ROUTES.listings.edit(data.listing_id) as Route);
    },
    onMutate: () => setRefusal(null),
    async onError(error) {
      setRefusal(await listingRefusal(error, t("submitErrorFallback"), refused));
    },
  });

  return (
    <form
      onSubmit={handleSubmit(
        (values) => mutation.mutate(values),
        // The field moved to is at the page's edge, its label cut off: Safari leaves it no margin.
        () =>
          requestAnimationFrame(() => document.activeElement?.scrollIntoView({ block: "center" })),
      )}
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

      <Controller
        control={form}
        name="pnus"
        render={({ field }) => (
          <ParcelsField
            value={field.value}
            onChange={field.onChange}
            error={tErr(errors.pnus?.message)}
            inputRef={field.ref}
          />
        )}
      />

      <div className="grid grid-cols-1 gap-x-4 gap-y-6 sm:grid-cols-2">
        <div className="flex flex-col gap-2">
          <SelectField
            name="category"
            label={tField("category")}
            options={CATEGORIES}
            optionLabel={(value) => tValue(`Category.${value}`)}
            placeholder={t("labels.selectPlaceholder")}
            register={register}
            error={tErr(errors.category?.message)}
          />
          {category === "factory" || category === "warehouse" ? (
            <Checkbox {...register("unit_only")}>{t("labels.unitOnly")}</Checkbox>
          ) : null}
        </div>
        <SelectField
          name="deal_type"
          label={tField("deal_type")}
          options={DEAL_TYPES}
          optionLabel={(value) => tValue(`DealType.${value}`)}
          placeholder={t("labels.selectPlaceholder")}
          register={register}
          error={tErr(errors.deal_type?.message)}
        />
        {amounts.map((name) => (
          <Controller
            key={name}
            control={form}
            name={name}
            render={({ field }) => (
              <Field
                id={name}
                label={t("labels.amount", { field: tField(name) })}
                hint={field.value ? formatPriceKrw(field.value) : undefined}
                error={tErr(errors[name]?.message)}
              >
                {(control) => (
                  <AmountInput
                    control={control}
                    value={field.value}
                    onChange={field.onChange}
                    onBlur={field.onBlur}
                    inputRef={field.ref}
                  />
                )}
              </Field>
            )}
          />
        ))}
      </div>

      <Checkbox {...register("price_negotiable")}>{t("labels.negotiable")}</Checkbox>

      <SelectField
        name="visibility"
        label={t("labels.visibility")}
        options={VISIBILITIES}
        optionLabel={(value) => tValue(`Visibility.${value}`)}
        placeholder={t("labels.selectPlaceholder")}
        register={register}
        error={tErr(errors.visibility?.message)}
      />

      <Field id="description" label={t("labels.description")}>
        {(control) => <Textarea {...control} rows={6} {...register("description")} />}
      </Field>

      <PhotoManager photos={photos} onChange={setPhotos} onBusyChange={setUploading} />

      {refusal ? (
        <p role="alert" className="text-body-sm text-error">
          {refusal}
        </p>
      ) : null}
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
