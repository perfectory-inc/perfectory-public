import { Slot } from "@radix-ui/react-slot";
import { cva, type VariantProps } from "class-variance-authority";
import * as React from "react";
import { cn } from "../lib/utils";

/*
 * Button variants for Gongzzang work surfaces.
 *
 * 기본: rounded-md (8px), height 40px, type-button (14px / 500 / tracking 0).
 * coral 은 primary 에만. 글자가 얹히거나 글자인 곳은 진한 coral(primary-active): 밝은 쪽은 흰 글자와 대비가 3.3 이라 WCAG AA(4.5)에 못 미친다.
 * 손가락으로 누르는 화면에서는 어느 크기든 44px 이상.
 * Secondary and ghost variants keep the interface quiet for repeated operational use.
 */
const buttonVariants = cva(
  "inline-flex shrink-0 items-center justify-center whitespace-nowrap font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-offset-2 focus-visible:ring-offset-canvas disabled:pointer-events-none disabled:opacity-50 pointer-coarse:min-h-11 pointer-coarse:min-w-11",
  {
    variants: {
      variant: {
        primary: "bg-primary-active text-on-primary active:opacity-90",
        secondary: "border border-hairline bg-canvas text-ink hover:bg-surface-soft",
        ghost: "text-ink hover:bg-surface-soft",
        link: "text-primary-active underline-offset-4 hover:underline",
        destructive: "bg-error text-white active:opacity-90",
      },
      size: {
        default: "h-10 rounded-md px-5 text-body-sm",
        sm: "h-9 rounded-sm px-3 text-body-sm",
        lg: "h-11 rounded-md px-8 text-body-sm",
        icon: "h-9 w-9 rounded-full border border-hairline bg-canvas",
      },
    },
    defaultVariants: { variant: "primary", size: "default" },
  },
);

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {
  asChild?: boolean;
}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, asChild = false, ...props }, ref) => {
    const Comp = asChild ? Slot : "button";
    return (
      <Comp className={cn(buttonVariants({ variant, size, className }))} ref={ref} {...props} />
    );
  },
);
Button.displayName = "Button";

export { buttonVariants };
