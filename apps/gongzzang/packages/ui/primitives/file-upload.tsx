import type * as React from "react";
import { cn } from "../lib/utils";
import { type ButtonProps, buttonVariants } from "./button";

export interface FileUploadProps {
  accept: string;
  multiple?: boolean;
  disabled?: boolean;
  onFiles: (files: File[]) => void;
  variant?: ButtonProps["variant"];
  className?: string;
  children: React.ReactNode;
}

/** A button that picks files: the browser's file input under a button's look, reached by keyboard as one. */
export function FileUpload({
  accept,
  multiple,
  disabled,
  onFiles,
  variant = "secondary",
  className,
  children,
}: FileUploadProps) {
  return (
    <label
      className={cn(
        buttonVariants({ variant }),
        "relative cursor-pointer self-start has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-primary has-[:focus-visible]:ring-offset-2 has-[:focus-visible]:ring-offset-canvas has-[:disabled]:pointer-events-none has-[:disabled]:opacity-50",
        className,
      )}
    >
      {children}
      <input
        type="file"
        accept={accept}
        multiple={multiple}
        disabled={disabled}
        className="sr-only"
        onChange={(event) => {
          const files = Array.from(event.target.files ?? []);
          // Emptied, so the same file picked again is a change too.
          event.target.value = "";
          if (files.length > 0) onFiles(files);
        }}
      />
    </label>
  );
}
