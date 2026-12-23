import { cva, type VariantProps } from "class-variance-authority";
import type * as React from "react";
import { cn } from "../lib/utils";

/*
 * Badge variants for compact status and category labels.
 * - default: surface-card 배경, ink text, caption (13px / 500), pill 모양
 * - coral: primary-active 배경, on-primary text, uppercase caption (12px / 500 / tracking 0)
 * - outline: hairline border, body text
 */
const badgeVariants = cva("inline-flex items-center rounded-full px-3 py-1 transition-colors", {
  variants: {
    variant: {
      default: "bg-surface-card text-ink text-caption font-medium",
      coral: "bg-primary-active text-on-primary text-overline font-medium uppercase",
      outline: "border border-hairline bg-canvas text-body text-caption font-medium",
    },
  },
  defaultVariants: { variant: "default" },
});

export interface BadgeProps
  extends React.HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

export const Badge = ({ className, variant, ...props }: BadgeProps) => (
  <span className={cn(badgeVariants({ variant, className }))} {...props} />
);
