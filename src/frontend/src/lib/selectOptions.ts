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
    /** 名稱旁的灰色小字，用來分辨相似的項目（`:port · 擁有者`）；來自 `data-hint`。/ Small grey text next to the name that tells similar items apart (`:port · owner`); from `data-hint`. */
    hint?: string;
    /** 連線狀態的小圓點；沒給就不畫。來自 `data-online`。/ The status dot; none when not given. From `data-online`. */
    online?: boolean;
    /** 搜尋用的文字（小寫）：名稱 + 提示。/ What search looks at (lower case): the name and the hint. */
    text: string;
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
    "data-hint"?: string;
    "data-online"?: boolean | "true" | "false";
}

/** 沒寫 value 的 <option> 以文字當值（同 HTML）。/ An <option> without a value uses its text (as in HTML). */
function textOf(node: ReactNode): string {
    let out = "";
    Children.forEach(node, (child) => {
        if (typeof child === "string" || typeof child === "number") out += String(child);
        else if (isValidElement(child)) out += textOf((child.props as { children?: ReactNode }).children);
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
            const hint = props["data-hint"] || undefined;
            const online = props["data-online"];
            into.push({
                key,
                value: props.value === undefined ? textOf(props.children) : String(props.value),
                label,
                disabled: groupDisabled || Boolean(props.disabled),
                hint,
                online: online === undefined ? undefined : online === true || online === "true",
                text: `${textOf(label)} ${hint ?? ""}`.trim().toLowerCase(),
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

/**
 * 選項超過這個數目就是「長清單」：選單頂端有搜尋框、底部顯示總數，手機上改成底部面板。
 * More options than this make a "long list": a search box at the top of the menu, the total at the
 * bottom, and a bottom sheet on phones.
 */
export const LONG_LIST = 8;

/**
 * 搜尋：空白分開的每個字都要出現在名稱或提示裡（不分大小寫）。群組裡一個都不剩就整組拿掉。
 * Search: every space-separated word has to appear in the name or the hint (case-insensitive). A
 * group left with nothing is dropped.
 */
export function filterEntries(entries: SelectEntry[], query: string): SelectEntry[] {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (words.length === 0) return entries;
    const hit = (option: SelectOption) => words.every((word) => option.text.includes(word));
    const out: SelectEntry[] = [];
    for (const entry of entries) {
        if (isOptionGroup(entry)) {
            const options = entry.options.filter(hit);
            if (options.length > 0) out.push({ ...entry, options });
        } else if (hit(entry)) {
            out.push(entry);
        }
    }
    return out;
}

/**
 * 鍵盤上下鍵：從 `from` 往 `step` 方向找下一個能選的，到頭就停在原地。`from` = -1 表示還沒有停在任何一項。
 * Arrow keys: the next option that can be picked from `from` in direction `step`; stays put at either
 * end. `from` = -1 means nothing is active yet.
 */
export function nextEnabled(options: SelectOption[], from: number, step: 1 | -1): number {
    for (let i = from + step; i >= 0 && i < options.length; i += step) {
        if (!options[i].disabled) return i;
    }
    if (from === -1 && step === -1) return nextEnabled(options, options.length, -1);
    return from;
}
