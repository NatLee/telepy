/**
 * 單選卡片：幾個選項並排，每個一句說明；選到的是橘框淡底，鍵盤焦點有外框。外層要有 `@container`（兩欄看那一欄的寬度），
 * 標題（fieldset + legend）由呼叫的人放。
 * Choice cards: a few options side by side, each with one line about it; the picked one has an orange border on a tint,
 * keyboard focus a ring. An ancestor must be an `@container` (two columns by that column's width); the caller puts the
 * title (fieldset + legend) around it.
 */
import * as React from "react";
import { cn } from "@/lib/utils";

/** 每一張單選卡片共用的樣子（另有自己內容的卡片也用）。/ The look every choice card shares (cards with content of their own use it too). */
export const CHOICE = "flex cursor-pointer gap-2.5 rounded-xl border border-border transition-colors hover:bg-muted/40 has-[:checked]:border-primary/60 has-[:checked]:bg-primary/6 has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-ring/60";

export function ChoiceCards<T extends string>({ name, value, onChange, options }: { name: string; value: T; onChange: (v: T) => void; options: { value: T; label: React.ReactNode; about: React.ReactNode }[] }) {
    return (
        <div className="grid gap-2 @md:grid-cols-2">
            {options.map((o) => (
                <label key={o.value} className={cn(CHOICE, "items-start px-3 py-2.5")}>
                    <input type="radio" name={name} value={o.value} checked={value === o.value} onChange={() => onChange(o.value)} className="mt-0.5 size-4 shrink-0 accent-primary" />
                    <span className="min-w-0">
                        <span className="block text-sm text-foreground">{o.label}</span>
                        <span className="block text-xs leading-relaxed text-muted-foreground">{o.about}</span>
                    </span>
                </label>
            ))}
        </div>
    );
}
