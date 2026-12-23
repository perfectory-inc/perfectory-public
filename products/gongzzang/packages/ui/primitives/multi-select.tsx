"use client";
import { cn } from "../lib/utils";

/*
 * MultiSelect chip toggles for compact filter surfaces.
 * 칩 토글 UI: inactive=transparent + muted text, active=cream-card surface + ink text.
 * pill 모양 (radius-pill) 으로 가벼운 분위기, padding 6px×14px.
 */
interface MultiSelectOption {
  value: string;
  label: string;
}

interface MultiSelectProps {
  options: MultiSelectOption[];
  value: string[];
  onValueChange: (next: string[]) => void;
  className?: string;
}

export function MultiSelect({ options, value, onValueChange, className }: MultiSelectProps) {
  const toggle = (v: string) => {
    if (value.includes(v)) onValueChange(value.filter((x) => x !== v));
    else onValueChange([...value, v]);
  };
  return (
    <div className={cn("flex flex-wrap gap-1.5 pointer-coarse:gap-2", className)}>
      {options.map((opt) => {
        const selected = value.includes(opt.value);
        return (
          <button
            key={opt.value}
            type="button"
            aria-pressed={selected}
            onClick={() => toggle(opt.value)}
            className={cn(
              "rounded-full px-3.5 py-1.5 pointer-coarse:min-h-11 text-caption font-medium transition-colors",
              "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-offset-2",
              selected
                ? "bg-ink text-canvas"
                : "border border-hairline bg-canvas text-body hover:bg-surface-soft",
            )}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}
