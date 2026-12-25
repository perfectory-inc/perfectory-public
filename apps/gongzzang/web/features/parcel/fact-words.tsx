"use client";

import { NextIntlClientProvider, useLocale, useMessages } from "next-intl";
import type { ReactNode } from "react";
import { FACTS } from "./facts";

const WORDS = Object.fromEntries(FACTS.map((fact) => [fact.id, fact.text]));

/** The facts' own words beside the app's: each fact's folder holds its text, read here as `parcel.<fact>`. */
export function FactWords({ children }: { children: ReactNode }) {
  const messages = useMessages();
  return (
    <NextIntlClientProvider locale={useLocale()} messages={{ ...messages, parcel: WORDS }}>
      {children}
    </NextIntlClientProvider>
  );
}
