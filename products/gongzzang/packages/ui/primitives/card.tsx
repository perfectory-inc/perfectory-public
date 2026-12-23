import * as React from "react";
import { cn } from "../lib/utils";

/*
 * Card surfaces for repeated product information blocks.
 * Surface 색은 prop 으로 받지 않고 className 으로 override.
 *
 * - 기본: canvas surface, hairline border
 * - "cream-card" surface: soft cream background, no border
 */
type CardSurface = "default" | "cream-card";

const surfaceClass: Record<CardSurface, string> = {
  default: "bg-canvas text-ink border border-hairline",
  "cream-card": "bg-surface-card text-ink",
};

interface CardProps extends React.HTMLAttributes<HTMLDivElement> {
  surface?: CardSurface;
}

export const Card = React.forwardRef<HTMLDivElement, CardProps>(
  ({ className, surface = "default", ...props }, ref) => (
    <div ref={ref} className={cn("rounded-lg", surfaceClass[surface], className)} {...props} />
  ),
);
Card.displayName = "Card";

export const CardHeader = React.forwardRef<HTMLDivElement, React.HTMLAttributes<HTMLDivElement>>(
  ({ className, ...props }, ref) => (
    <div ref={ref} className={cn("flex flex-col gap-1.5 p-8", className)} {...props} />
  ),
);
CardHeader.displayName = "CardHeader";

export const CardTitle = React.forwardRef<
  HTMLHeadingElement,
  React.HTMLAttributes<HTMLHeadingElement>
>(({ className, ...props }, ref) => (
  <h3 ref={ref} className={cn("text-title-md font-semibold leading-title", className)} {...props} />
));
CardTitle.displayName = "CardTitle";

export const CardDescription = React.forwardRef<
  HTMLParagraphElement,
  React.HTMLAttributes<HTMLParagraphElement>
>(({ className, ...props }, ref) => (
  <p ref={ref} className={cn("text-body-sm text-muted", className)} {...props} />
));
CardDescription.displayName = "CardDescription";

export const CardContent = React.forwardRef<HTMLDivElement, React.HTMLAttributes<HTMLDivElement>>(
  ({ className, ...props }, ref) => (
    <div ref={ref} className={cn("p-8 pt-0", className)} {...props} />
  ),
);
CardContent.displayName = "CardContent";

export const CardFooter = React.forwardRef<HTMLDivElement, React.HTMLAttributes<HTMLDivElement>>(
  ({ className, ...props }, ref) => (
    <div ref={ref} className={cn("flex items-center p-8 pt-0", className)} {...props} />
  ),
);
CardFooter.displayName = "CardFooter";
