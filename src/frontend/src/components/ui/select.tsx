"use client"

/**
 * 下拉選單的零件（Radix Select）。一般的單選清單用 components/ui/select-box.tsx 的 SelectBox，
 * 一個標籤就好；選項裡要放圖示、兩行文字這類內容時才直接組這些零件。兩者是同一套外觀。
 * The parts of a dropdown (Radix Select). An ordinary single-choice list is one SelectBox tag
 * (components/ui/select-box.tsx); compose these parts directly only when an option holds more than
 * text (an icon, a second line). Both look the same.
 */

import * as React from "react"
import { CheckIcon, ChevronDownIcon, ChevronUpIcon } from "lucide-react"
import { Select as SelectPrimitive } from "radix-ui"

import { cn } from "@/lib/utils"
import { useI18n } from "@/lib/i18n"

function Select({
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Root>) {
  return <SelectPrimitive.Root data-slot="select" {...props} />
}

function SelectGroup({
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Group>) {
  return <SelectPrimitive.Group data-slot="select-group" {...props} />
}

function SelectValue({
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Value>) {
  return <SelectPrimitive.Value data-slot="select-value" {...props} />
}

/**
 * 外框的樣子（框線、底色、hover / focus / 開啟 / 錯誤），不含尺寸；SelectBox 也用這一份。
 * How the box looks (border, surface, hover / focus / open / invalid) without its size; SelectBox
 * uses the same.
 */
const selectTriggerLook =
  "border-input data-[placeholder]:text-muted-foreground [&_svg:not([class*='text-'])]:text-muted-foreground hover:border-foreground/30 focus-visible:border-primary focus-visible:ring-primary/20 data-[state=open]:border-primary aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40 aria-invalid:border-destructive group/select-trigger flex items-center justify-between gap-2 rounded-md border bg-card text-foreground transition-[color,box-shadow,border-color] outline-none focus-visible:ring-[3px] disabled:cursor-not-allowed disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4"

/** 右側的箭頭，開啟時翻過來。/ The chevron at the right; it flips while the menu is open. */
function SelectChevron() {
  return (
    <SelectPrimitive.Icon asChild>
      <ChevronDownIcon className="size-4 opacity-60 transition-transform duration-150 group-data-[state=open]/select-trigger:rotate-180 motion-reduce:transition-none" />
    </SelectPrimitive.Icon>
  )
}

function SelectTrigger({
  className,
  size = "default",
  children,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Trigger> & {
  size?: "sm" | "default"
}) {
  return (
    <SelectPrimitive.Trigger
      data-slot="select-trigger"
      data-size={size}
      className={cn(
        selectTriggerLook,
        "w-fit px-3 py-2 text-sm whitespace-nowrap data-[size=default]:h-9 data-[size=sm]:h-8 *:data-[slot=select-value]:line-clamp-1 *:data-[slot=select-value]:flex *:data-[slot=select-value]:items-center *:data-[slot=select-value]:gap-2",
        className
      )}
      {...props}
    >
      {children}
      <SelectChevron />
    </SelectPrimitive.Trigger>
  )
}

function SelectContent({
  className,
  children,
  position = "popper",
  align = "start",
  sideOffset = 4,
  collisionPadding = 8,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Content>) {
  return (
    <SelectPrimitive.Portal>
      <SelectPrimitive.Content
        data-slot="select-content"
        className={cn(
          "bg-popover text-popover-foreground data-[state=open]:animate-pop-in data-[state=closed]:animate-pop-out relative z-50 max-h-[min(var(--radix-select-content-available-height),24rem)] max-w-[min(var(--radix-select-content-available-width),max(var(--radix-select-trigger-width),28rem))] min-w-[8rem] origin-(--radix-select-content-transform-origin) overflow-x-hidden overflow-y-auto rounded-lg shadow-pop",
          className
        )}
        position={position}
        align={align}
        sideOffset={sideOffset}
        collisionPadding={collisionPadding}
        {...props}
      >
        <SelectScrollUpButton />
        <SelectPrimitive.Viewport
          className={cn(
            "p-1.5",
            position === "popper" &&
              "w-full min-w-[var(--radix-select-trigger-width)] scroll-my-1"
          )}
        >
          {children}
        </SelectPrimitive.Viewport>
        <SelectScrollDownButton />
      </SelectPrimitive.Content>
    </SelectPrimitive.Portal>
  )
}

function SelectLabel({
  className,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Label>) {
  return (
    <SelectPrimitive.Label
      data-slot="select-label"
      className={cn("text-muted-foreground px-2.5 pt-2 pb-1 text-xs", className)}
      {...props}
    />
  )
}

function SelectItem({
  className,
  children,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Item>) {
  return (
    <SelectPrimitive.Item
      data-slot="select-item"
      className={cn(
        "focus:bg-accent focus:text-accent-foreground data-[state=checked]:text-primary [&_svg:not([class*='text-'])]:text-muted-foreground relative flex w-full cursor-default items-center gap-2 rounded-sm py-1.5 pr-8 pl-2.5 text-sm [overflow-wrap:anywhere] outline-hidden select-none pointer-coarse:min-h-11 data-[disabled]:pointer-events-none data-[disabled]:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4 *:[span]:last:flex *:[span]:last:min-w-0 *:[span]:last:flex-1 *:[span]:last:items-center *:[span]:last:gap-2",
        className
      )}
      {...props}
    >
      <span
        data-slot="select-item-indicator"
        className="absolute right-2 flex size-3.5 items-center justify-center"
      >
        <SelectPrimitive.ItemIndicator>
          <CheckIcon className="size-4 text-primary" />
        </SelectPrimitive.ItemIndicator>
      </span>
      <SelectPrimitive.ItemText>{children}</SelectPrimitive.ItemText>
    </SelectPrimitive.Item>
  )
}

function SelectSeparator({
  className,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.Separator>) {
  return (
    <SelectPrimitive.Separator
      data-slot="select-separator"
      className={cn("bg-border pointer-events-none -mx-1.5 my-1.5 h-px", className)}
      {...props}
    />
  )
}

/**
 * 上下還有內容時的那一條：有底色、有分隔線、有字，不是只有一個小箭頭；滑鼠停在上面會自己捲。
 * The strip shown while there is more above / below: a surface, a hairline and a word, not just a
 * small arrow; hovering it scrolls.
 */
const scrollStrip =
  "flex h-7 shrink-0 cursor-default items-center justify-center gap-1 bg-popover text-xs text-muted-foreground pointer-coarse:h-9"

function SelectScrollUpButton({
  className,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.ScrollUpButton>) {
  const { t } = useI18n()
  return (
    <SelectPrimitive.ScrollUpButton
      data-slot="select-scroll-up-button"
      className={cn(scrollStrip, "border-b border-border", className)}
      {...props}
    >
      <ChevronUpIcon className="size-3.5" />
      {t("ui.moreAbove")}
    </SelectPrimitive.ScrollUpButton>
  )
}

function SelectScrollDownButton({
  className,
  ...props
}: React.ComponentProps<typeof SelectPrimitive.ScrollDownButton>) {
  const { t } = useI18n()
  return (
    <SelectPrimitive.ScrollDownButton
      data-slot="select-scroll-down-button"
      className={cn(scrollStrip, "border-t border-border", className)}
      {...props}
    >
      <ChevronDownIcon className="size-3.5" />
      {t("ui.moreBelow")}
    </SelectPrimitive.ScrollDownButton>
  )
}

export {
  Select,
  SelectChevron,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectScrollDownButton,
  SelectScrollUpButton,
  SelectSeparator,
  SelectTrigger,
  selectTriggerLook,
  SelectValue,
}
