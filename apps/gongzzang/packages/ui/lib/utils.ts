import { type ClassValue, clsx } from "clsx";
import { extendTailwindMerge } from "tailwind-merge";

// The sizes tokens/theme.css adds: unnamed here, `text-caption` would count as a colour and drop out beside `text-muted`.
const twMerge = extendTailwindMerge({
  extend: {
    theme: {
      text: [
        "display-md",
        "display-sm",
        "title-lg",
        "title-md",
        "body-md",
        "body-sm",
        "caption",
        "overline",
      ],
      leading: ["title"],
      shadow: ["soft", "card"],
    },
  },
});

export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}
