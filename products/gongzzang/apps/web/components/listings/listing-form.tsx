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
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { isHTTPError } from "ky";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { type UseFormRegister, useForm } from "react-hook-form";
import { toast } from "sonner";

import { type ListingPhoto, PhotoManager } from "@/components/listings/photo-manager";
import {
  createListing,
  editListing,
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
} from "@/lib/listings/schema";
import { ROUTES } from "@/lib/routes";

const SELECT_CLASS =
  "flex h-10 w-full rounded-[var(--radius-md)] border border-[var(--color-hairline)] bg-[var(--color-canvas)] px-3.5";

function nullableNumber(value: unknown): number | null {
  return value === "" || value === null || Number.isNaN(value) ? null : Number(value);
}

function stringProperty(body: unknown, key: "title" | "detail"): string | null {
  if (typeof body !== "object" || body === null || !(key in body)) return null;
  const value = (body as Record<string, unknown>)[key];
  return typeof value === "string" ? value : null;
}

export async function showCreateListingHttpError(
  error: unknown,
  fallbackTitle: string,
): Promise<void> {
  if (!isHTTPError(error)) {
    toast.error(fallbackTitle);
    return;
  }
  try {
    const body: unknown = await error.response.json();
    const title = stringProperty(body, "title") ?? fallbackTitle;
    const detail = stringProperty(body, "detail");
    toast.error(detail ? `${title}: ${detail}` : title);
  } catch {
    toast.error(fallbackTitle);
  }
}

interface SelectFieldProps {
  name: "category" | "asset_type" | "deal_type";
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
          description: "",
        },
    mode: "onBlur",
  });
  const [photos, setPhotos] = useState<ListingPhoto[]>(
    () => held?.photos.map(({ key, url }) => ({ key, src: url })) ?? [],
  );
  const [uploading, setUploading] = useState(false);

  const dealType = watch("deal_type");
  const amounts: readonly ("sale_price_krw" | "deposit_krw" | "monthly_rent_krw")[] = dealType
    ? DEAL_AMOUNTS[dealType]
    : [];

  const mutation = useMutation({
    mutationFn: (values: CreateListingFormValues) => {
      const keys = photos.map((photo) => photo.key);
      return held ? editListing(held.listing, values, keys) : createListing(values, keys);
    },
    onSuccess(data) {
      toast.success(held ? t("editSuccess") : t("submitSuccess", { id: data.listing_id }));
      // The edit page reads the newest version again, its photos' signed addresses fresh.
      void queryClient.invalidateQueries({ queryKey: newestListingKey(data.listing_id) });
      router.push(ROUTES.listings.edit(data.listing_id) as Route);
    },
    onError(error) {
      void showCreateListingHttpError(error, t("submitErrorFallback"));
    },
  });

  return (
    <form
      onSubmit={handleSubmit((values) => mutation.mutate(values))}
      className="space-y-6"
      noValidate
    >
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

      <div className="grid grid-cols-3 gap-4">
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

      <Button type="submit" disabled={uploading || isSubmitting || mutation.isPending}>
        {isSubmitting || mutation.isPending
          ? t("submit.pending")
          : held
            ? t("submit.edit")
            : t("submit.idle")}
      </Button>
    </form>
  );
}
