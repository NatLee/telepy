/**
 * 把 <option> / <optgroup> 子節點讀成 SelectBox 畫選單用的資料。呼叫端照 HTML 的寫法寫選項，
 * 這裡負責展開陣列、Fragment 與條件式，並處理 Radix Select 不收的空字串值。
 * Reads <option> / <optgroup> children into the data SelectBox draws its menu from. Call sites
 * write options the HTML way; this flattens arrays, fragments and conditionals, and deals with
 * the empty-string value Radix Select refuses.
 */
import { Children, Fragment, isValidElement, type ReactNode } from "react";

export interface SelectOption {
    key: string;
    /** 呼叫端看到的值。/ The value the caller sees. */
    value: string;
    label: ReactNode;
    disabled: boolean;
}

export interface SelectOptionGroup {
    key: string;
    label: ReactNode;
    options: SelectOption[];
}

export type SelectEntry = SelectOption | SelectOptionGroup;

export function isOptionGroup(entry: SelectEntry): entry is SelectOptionGroup {
    return "options" in entry;
}

/**
 * Radix 的項目值不能是空字串（空字串代表「沒選」），但 <option value=""> 很常見（「全部」）。
 * 選單內部改用這個值，進出時換回來。
 * A Radix item value cannot be "" (it means "nothing chosen"), yet <option value=""> is common
 * ("All"). The menu uses this value inside and swaps it back on the way out.
 */
export const EMPTY_VALUE = "__select_box_empty__";

export function encodeValue(value: string): string {
    return value === "" ? EMPTY_VALUE : value;
}

export function decodeValue(value: string): string {
    return value === EMPTY_VALUE ? "" : value;
}

interface OptionProps {
    value?: string | number | readonly string[];
    disabled?: boolean;
    label?: string;
    children?: ReactNode;
}

/** 沒寫 value 的 <option> 以文字當值（同 HTML）。/ An <option> without a value uses its text (as in HTML). */
function textOf(node: ReactNode): string {
    let out = "";
    Children.forEach(node, (child) => {
        if (typeof child === "string" || typeof child === "number") out += String(child);
    });
    return out;
}

function walk(children: ReactNode, groupDisabled: boolean, into: SelectEntry[], allowGroups: boolean, prefix = ""): void {
    for (const child of Children.toArray(children)) {
        if (!isValidElement(child)) continue;
        // Fragment 裡的 key 只在那個 Fragment 內唯一，所以帶上外層的 key。
        // Keys inside a fragment are unique only within it, so the outer key goes in front.
        const key = `${prefix}${child.key ?? into.length}`;
        if (child.type === Fragment) {
            walk((child.props as { children?: ReactNode }).children, groupDisabled, into, allowGroups, `${key}/`);
        } else if (child.type === "option") {
            const props = child.props as OptionProps;
            const label = props.children ?? props.label ?? "";
            into.push({
                key,
                value: props.value === undefined ? textOf(props.children) : String(props.value),
                label,
                disabled: groupDisabled || Boolean(props.disabled),
            });
        } else if (child.type === "optgroup" && allowGroups) {
            const props = child.props as { label?: ReactNode; disabled?: boolean; children?: ReactNode };
            const options: SelectEntry[] = [];
            walk(props.children, groupDisabled || Boolean(props.disabled), options, false, `${key}/`);
            into.push({ key, label: props.label ?? "", options: options as SelectOption[] });
        }
    }
}

export function readOptions(children: ReactNode): SelectEntry[] {
    const entries: SelectEntry[] = [];
    walk(children, false, entries, true);
    return entries;
}

export function flatOptions(entries: SelectEntry[]): SelectOption[] {
    return entries.flatMap((entry) => (isOptionGroup(entry) ? entry.options : [entry]));
}

/**
 * 目前值對應的選項；值相同的選項取第一個（同原生 <select>）。沒有對應的就是 undefined，
 * 外框顯示 placeholder，而不是假裝選了第一個。
 * The option for the current value; the first one wins when values repeat (as a native <select>
 * does). No match gives undefined, and the box shows its placeholder instead of pretending the
 * first option is chosen.
 */
export function selectedOption(entries: SelectEntry[], value: string | undefined): SelectOption | undefined {
    if (value === undefined) return undefined;
    return flatOptions(entries).find((option) => option.value === value);
}
