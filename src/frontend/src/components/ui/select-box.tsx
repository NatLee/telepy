"use client";

/**
 * 全站共用的下拉選單：外框對齊 Input（同高、同框線、同 focus ring），點開是自己畫的選單，不是瀏覽器的。
 * 選項照 HTML 寫 <option> / <optgroup>，所以從 <select> 換過來只要改標籤名和 onChange：
 *
 *     <SelectBox value={sort} onValueChange={(v) => setSort(v as Sort)} aria-label={t("…")}>
 *         <option value="name">{t("…")}</option>
 *         <optgroup label={t("…")}>…</optgroup>
 *     </SelectBox>
 *
 * - `className` 放在外框上，裡面的按鈕跟著外框的高度與字級（`h-8 text-xs` 就是小的那種）。
 * - 沒給寬度時，外框寬度取最寬的選項（同原生 <select>），換選項時旁邊的東西不會跳。
 * - 值是空字串的選項（「全部」）照常可用；值不在選項裡時顯示 `placeholder`。
 * - 一個選項都沒有時，選單裡是 Tapi 加一句「還沒有可以選的項目」，不是空盒子。
 * - 選項裡要放圖示或兩行文字時，改用 components/ui/select.tsx 的零件自己組。
 *
 * The site's dropdown: a box that matches Input (same height, border, focus ring) and opens a menu
 * we draw ourselves, not the browser's. Options are written as <option> / <optgroup>, so moving
 * from a <select> means renaming the tag and onChange.
 *
 * - `className` goes on the wrapper and the button follows its height and font size (`h-8 text-xs`
 *   = the small one).
 * - With no width given the box is as wide as its widest option (as a native <select> is), so
 *   nothing next to it moves when the choice changes.
 * - An option whose value is "" ("All") works as usual; a value that is not listed shows `placeholder`.
 * - With no options at all the menu shows Tapi and "Nothing to choose from yet", not an empty box.
 * - For options holding an icon or a second line, compose the parts in components/ui/select.tsx.
 */
import * as React from "react";
import { Select as SelectPrimitive } from "radix-ui";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { Tapi } from "@/components/brand/Tapi";
import {
    decodeValue,
    encodeValue,
    flatOptions,
    isOptionGroup,
    readOptions,
    selectedOption,
    type SelectOption,
} from "@/lib/selectOptions";
import {
    Select,
    SelectChevron,
    SelectContent,
    SelectGroup,
    SelectItem,
    SelectLabel,
    SelectSeparator,
    selectTriggerLook,
} from "./select";

export interface SelectBoxProps {
    value?: string | number | null;
    defaultValue?: string | number;
    onValueChange?: (value: string) => void;
    /** <option> / <optgroup>，可以是陣列、Fragment、條件式。/ <option> / <optgroup>; arrays, fragments and conditionals are fine. */
    children?: React.ReactNode;
    /** 值不在選項裡時外框顯示的字。/ Shown in the box while the value matches no option. */
    placeholder?: React.ReactNode;
    disabled?: boolean;
    /** 外框的 class：寬、高、字級、字型。/ Classes for the wrapper: width, height, font size, font. */
    className?: string;
    /** 選單的 class（例如 `font-mono`；選單畫在 portal 裡，不會繼承外框的字型）。/ Classes for the menu (e.g. `font-mono`; it is drawn in a portal and does not inherit the box's font). */
    menuClassName?: string;
    /** 選單對齊外框的哪一邊。/ Which edge of the box the menu lines up with. */
    align?: "start" | "center" | "end";
    id?: string;
    name?: string;
    required?: boolean;
    title?: string;
    autoFocus?: boolean;
    "aria-label"?: string;
    "aria-labelledby"?: string;
    "aria-describedby"?: string;
    "aria-invalid"?: boolean | "true" | "false";
}

function Option({ option }: { option: SelectOption }) {
    return (
        <SelectItem value={encodeValue(option.value)} disabled={option.disabled}>
            {option.label}
        </SelectItem>
    );
}

export function SelectBox({
    value,
    defaultValue,
    onValueChange,
    children,
    placeholder,
    disabled,
    className,
    menuClassName,
    align = "start",
    name,
    required,
    ...triggerProps
}: SelectBoxProps) {
    const { t } = useI18n();
    const entries = React.useMemo(() => readOptions(children), [children]);
    const controlled = value !== undefined;
    const [inner, setInner] = React.useState(defaultValue === undefined ? undefined : String(defaultValue));
    const current = controlled ? (value === null ? undefined : String(value)) : inner;
    const selected = selectedOption(entries, current);

    return (
        <Select
            // 值不在選項裡 = 沒選（Radix 的空字串）。/ A value that is not listed = nothing chosen (Radix's "").
            value={selected ? encodeValue(selected.value) : ""}
            onValueChange={(next) => {
                // Radix 在清掉選取時也會送空字串，那不是使用者選的。/ Radix also sends "" when it clears the choice; nobody picked that.
                if (next === "") return;
                const decoded = decodeValue(next);
                if (!controlled) setInner(decoded);
                onValueChange?.(decoded);
            }}
            disabled={disabled}
            name={name}
            required={required}
        >
            <span data-slot="select-box" className={cn("relative block h-9 text-sm", className)}>
                <SelectPrimitive.Trigger
                    data-slot="select-trigger"
                    className={cn(selectTriggerLook, "h-full w-full min-w-0 pr-2.5 pl-3 text-left")}
                    {...triggerProps}
                >
                    <span className="grid min-w-0 flex-1">
                        {/* 每個選項都疊在同一格裡撐寬度，看得到的只有選中的那個。
                            Every option sits in the same cell to set the width; only the chosen one shows. */}
                        {flatOptions(entries).map((option) => (
                            <span key={option.key} aria-hidden className="invisible col-start-1 row-start-1 h-0 overflow-hidden whitespace-nowrap">
                                {option.label}
                            </span>
                        ))}
                        <span className="col-start-1 row-start-1 truncate">
                            <SelectPrimitive.Value placeholder={placeholder}>{selected?.label}</SelectPrimitive.Value>
                        </span>
                    </span>
                    <SelectChevron />
                </SelectPrimitive.Trigger>
            </span>
            <SelectContent align={align} className={menuClassName}>
                {/* 一個選項都沒有：不開一個空盒子，Tapi 出來說一聲。/ No options at all: instead of an empty box, Tapi says so. */}
                {entries.length === 0 && (
                    <div data-slot="select-empty" className="flex items-center gap-2.5 px-2.5 py-2 text-sm text-muted-foreground">
                        <Tapi size={26} className="shrink-0" />
                        {t("ui.selectEmpty")}
                    </div>
                )}
                {entries.map((entry, index) =>
                    isOptionGroup(entry) ? (
                        <React.Fragment key={entry.key}>
                            {index > 0 && <SelectSeparator />}
                            <SelectGroup>
                                <SelectLabel>{entry.label}</SelectLabel>
                                {entry.options.map((option) => <Option key={option.key} option={option} />)}
                            </SelectGroup>
                        </React.Fragment>
                    ) : (
                        <Option key={entry.key} option={entry} />
                    ),
                )}
            </SelectContent>
        </Select>
    );
}
