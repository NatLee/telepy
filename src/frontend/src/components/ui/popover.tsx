"use client"

import * as React from "react"
import { Popover as PopoverPrimitive } from "radix-ui"

import { cn } from "@/lib/utils"

function Popover({
  ...props
}: React.ComponentProps<typeof PopoverPrimitive.Root>) {
  return <PopoverPrimitive.Root data-slot="popover" {...props} />
}

function PopoverTrigger({
  ...props
}: React.ComponentProps<typeof PopoverPrimitive.Trigger>) {
  return <PopoverPrimitive.Trigger data-slot="popover-trigger" {...props} />
}

function PopoverAnchor({
  ...props
}: React.ComponentProps<typeof PopoverPrimitive.Anchor>) {
  return <PopoverPrimitive.Anchor data-slot="popover-anchor" {...props} />
}

// 和 dropdown menu 同一種浮層：bg-popover + shadow-pop，高度不超過可用空間，放不下的在裡面捲（少了捲動，內容會畫到框外）。
// 自己安排捲動區的呼叫端傳 `overflow-hidden` 蓋掉。
// Same surface as the dropdown menu (bg-popover + shadow-pop), never taller than the space available; what does not fit
// scrolls inside (without that it was painted outside the box). Callers with their own scroll area pass `overflow-hidden`.
function PopoverContent({
  className,
  align = "center",
  sideOffset = 4,
  collisionPadding = 12,
  ...props
}: React.ComponentProps<typeof PopoverPrimitive.Content>) {
  return (
    <PopoverPrimitive.Portal>
      <PopoverPrimitive.Content
        data-slot="popover-content"
        align={align}
        sideOffset={sideOffset}
        collisionPadding={collisionPadding}
        className={cn(
          "bg-popover text-popover-foreground data-[state=open]:animate-pop-in data-[state=closed]:animate-pop-out z-50 max-h-(--radix-popover-content-available-height) w-72 overflow-y-auto overscroll-contain origin-(--radix-popover-content-transform-origin) rounded-lg shadow-pop outline-none",
          className
        )}
        {...props}
      />
    </PopoverPrimitive.Portal>
  )
}

export { Popover, PopoverAnchor, PopoverTrigger, PopoverContent }
