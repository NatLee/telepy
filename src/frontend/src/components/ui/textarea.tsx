import * as React from "react"

import { cn } from "@/lib/utils"

/** autoFocus 也標在 DOM 上，理由見 `ui/input.tsx`。/ autoFocus is marked in the DOM too; see `ui/input.tsx` for why. */
function Textarea({ className, autoFocus, ...props }: React.ComponentProps<"textarea">) {
  return (
    <textarea
      data-slot="textarea"
      autoFocus={autoFocus}
      data-autofocus={autoFocus || undefined}
      className={cn(
        "placeholder:text-muted-foreground/80 selection:bg-primary selection:text-primary-foreground border-input flex min-h-20 w-full min-w-0 rounded-md border bg-card px-3 py-2 text-base transition-[color,box-shadow,border-color] outline-none disabled:cursor-not-allowed disabled:opacity-60 md:text-sm",
        "hover:border-foreground/30 focus-visible:border-primary focus-visible:ring-primary/20 focus-visible:ring-[3px]",
        "aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40 aria-invalid:border-destructive",
        className
      )}
      {...props}
    />
  )
}

export { Textarea }
