"use client";

import * as React from "react";
import { Button, type ButtonProps } from "./button";

export interface PostFormProps
  extends Omit<React.FormHTMLAttributes<HTMLFormElement>, "method" | "onSubmit"> {
  /** The button's words, and what it says while the form is on its way. */
  submit: string;
  pending: string;
  variant?: ButtonProps["variant"];
}

/** A form the browser itself posts and then leaves the page with: its button locks, so it is sent once. */
export function PostForm({ submit, pending, variant, children, ...form }: PostFormProps) {
  const [sending, setSending] = React.useState(false);
  React.useEffect(() => {
    // Coming back brings the page as it was left, locked.
    const back = (event: PageTransitionEvent) => {
      if (event.persisted) setSending(false);
    };
    window.addEventListener("pageshow", back);
    return () => window.removeEventListener("pageshow", back);
  }, []);
  return (
    <form {...form} method="POST" onSubmit={() => setSending(true)}>
      {children}
      <Button type="submit" size="lg" variant={variant} className="w-full" disabled={sending}>
        {sending ? pending : submit}
      </Button>
    </form>
  );
}
