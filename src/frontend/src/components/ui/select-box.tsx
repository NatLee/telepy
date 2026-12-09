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
 * - 選項可以帶辨識資訊：`<option data-online={bool} data-hint=":24301 · nat">` = 名稱前的狀態點、名稱後的灰色小字
 *   （通道一律用 components/tunnels/tunnelOption.tsx 的 `tunnelOption()` 產生）。
 * - 選項超過 `LONG_LIST`（8）個是長清單：選單頂端有搜尋框（找名稱與提示，提示字裡寫共幾項）、下面還有時清單底部淡出並寫
 *   「往下還有 N 項」；手機上改成從底部滑出的面板。`searchable` 可以強制開或關。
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
 * - An option can carry what tells it apart: `<option data-online={bool} data-hint=":24301 · nat">` = a
 *   status dot before the name and small grey text after it (tunnels always come from `tunnelOption()`
 *   in components/tunnels/tunnelOption.tsx).
 * - More than `LONG_LIST` (8) options make a long list: a search box at the top of the menu (it looks
 *   at names and hints), the total at the bottom, a "More below" strip while there is more; on phones
 *   it becomes a sheet from the bottom edge. `searchable` forces it on or off.
 * - For options holding an icon or a second line, compose the parts in components/ui/select.tsx.
 */
import * as React from "react";
import { Dialog as DialogPrimitive, Select as SelectPrimitive } from "radix-ui";
import { CheckIcon, ChevronDownIcon, SearchIcon, XIcon } from "lucide-react";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { Tapi } from "@/components/brand/Tapi";
import {
    decodeValue,
    encodeValue,
    filterEntries,
    flatOptions,
    isOptionGroup,
    LONG_LIST,
    nextEnabled,
    readOptions,
    selectedOption,
    type SelectEntry,
    type SelectOption,
} from "@/lib/selectOptions";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { DialogOverlay, DialogPortal } from "./dialog";
import { Popover, PopoverAnchor, PopoverContent } from "./popover";
import { NoMatch } from "./tapi-note";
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
    /** 搜尋框 + 總數；不給 = 選項超過 LONG_LIST 個才有。/ The search box and the total; by default only with more than LONG_LIST options. */
    searchable?: boolean;
    /**
     * 外框裡選中的那一項太長時換行，不用省略號截斷（外框跟著長高：`className` 給 `h-auto min-h-*`）。給名稱是句子的選項用。
     * The chosen option wraps inside the box when it is too long, instead of being cut with an ellipsis (the box grows:
     * give `className` `h-auto min-h-*`). For options whose names are sentences.
     */
    wrapValue?: boolean;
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

const DOT = "inline-block size-2 shrink-0 rounded-full";

/** 一個選項的樣子：狀態點、名稱、灰色提示。外框與選單共用。/ What an option looks like: dot, name, grey hint. The box and the menu share it. */
function OptionFace({ option, wrap }: { option: SelectOption; wrap: boolean }) {
    if (option.online === undefined && !option.hint) return <>{option.label}</>;
    return (
        <span className={cn("items-baseline gap-x-2", wrap ? "flex w-full flex-wrap" : "inline-flex max-w-full min-w-0")}>
            {option.online !== undefined && (
                <span aria-hidden className={cn(DOT, "self-center", option.online ? "bg-success" : "bg-muted-foreground/40")} />
            )}
            <span className={wrap ? "min-w-0" : "truncate"}>{option.label}</span>
            {/* 選單裡提示靠右成一欄，連接埠才能一眼掃過；外框裡緊跟在名稱後面。
                In a menu the hint sits in a right-hand column so ports can be scanned; in the box it follows the name. */}
            {option.hint && <span className={cn("text-[0.85em] text-muted-foreground tabular-nums", wrap ? "ml-auto pl-2 text-right" : "shrink-0")}>{option.hint}</span>}
        </span>
    );
}

/** 外框裡面：每個選項疊在同一格撐寬度，看得到的只有選中的那個。/ Inside the box: every option sits in one cell to set the width; only the chosen one shows. */
function BoxFace({ options, children, wrap = false }: { options: SelectOption[]; children: React.ReactNode; wrap?: boolean }) {
    return (
        <span className="grid min-w-0 flex-1">
            {options.map((option) => (
                <span key={option.key} aria-hidden className="invisible col-start-1 row-start-1 h-0 overflow-hidden whitespace-nowrap">
                    <OptionFace option={option} wrap={false} />
                </span>
            ))}
            <span className={cn("col-start-1 row-start-1", wrap ? "min-w-0 leading-snug [overflow-wrap:anywhere]" : "truncate")}>{children}</span>
        </span>
    );
}

const boxClass = "h-full w-full min-w-0 pr-2.5 pl-3 text-left";

/** 一個選項都沒有：不開一個空盒子，Tapi 出來說一聲。/ No options at all: instead of an empty box, Tapi says so. */
function EmptyMenu() {
    const { t } = useI18n();
    return (
        <div data-slot="select-empty" className="flex items-center gap-2.5 px-2.5 py-2 text-sm text-muted-foreground">
            <Tapi size={26} className="shrink-0" />
            {t("ui.selectEmpty")}
        </div>
    );
}

export function SelectBox({ value, defaultValue, onValueChange, children, searchable, ...rest }: SelectBoxProps) {
    const entries = React.useMemo(() => readOptions(children), [children]);
    const options = React.useMemo(() => flatOptions(entries), [entries]);
    const controlled = value !== undefined;
    const [inner, setInner] = React.useState(defaultValue === undefined ? undefined : String(defaultValue));
    const current = controlled ? (value === null ? undefined : String(value)) : inner;
    const selected = selectedOption(entries, current);
    const pick = (next: string) => {
        if (!controlled) setInner(next);
        if (next !== selected?.value) onValueChange?.(next);
    };
    const View = (searchable ?? options.length > LONG_LIST) ? LongSelect : ShortSelect;
    return <View entries={entries} options={options} selected={selected} pick={pick} {...rest} />;
}

type ViewProps = Omit<SelectBoxProps, "value" | "defaultValue" | "onValueChange" | "children" | "searchable"> & {
    entries: SelectEntry[];
    options: SelectOption[];
    selected: SelectOption | undefined;
    pick: (value: string) => void;
};

/** 短清單：Radix Select，選單在外框下方原地展開。/ A short list: Radix Select, the menu opens in place under the box. */
function ShortSelect({ entries, options, selected, pick, placeholder, disabled, className, menuClassName, align = "start", name, required, wrapValue = false, ...triggerProps }: ViewProps) {
    const item = (option: SelectOption) => (
        <SelectItem key={option.key} value={encodeValue(option.value)} disabled={option.disabled} textValue={option.text}>
            <OptionFace option={option} wrap />
        </SelectItem>
    );
    return (
        <Select
            // 值不在選項裡 = 沒選（Radix 的空字串）。/ A value that is not listed = nothing chosen (Radix's "").
            value={selected ? encodeValue(selected.value) : ""}
            // Radix 在清掉選取時也會送空字串，那不是使用者選的。/ Radix also sends "" when it clears the choice; nobody picked that.
            onValueChange={(next) => { if (next !== "") pick(decodeValue(next)); }}
            disabled={disabled}
            name={name}
            required={required}
        >
            <span data-slot="select-box" className={cn("relative block h-9 text-sm", className)}>
                <SelectPrimitive.Trigger data-slot="select-trigger" className={cn(selectTriggerLook, boxClass, wrapValue && "py-1.5")} {...triggerProps}>
                    <BoxFace options={options} wrap={wrapValue}>
                        <SelectPrimitive.Value placeholder={placeholder}>{selected && <OptionFace option={selected} wrap={wrapValue} />}</SelectPrimitive.Value>
                    </BoxFace>
                    <SelectChevron />
                </SelectPrimitive.Trigger>
            </span>
            <SelectContent align={align} className={menuClassName}>
                {entries.length === 0 && <EmptyMenu />}
                {entries.map((entry, index) =>
                    isOptionGroup(entry) ? (
                        <React.Fragment key={entry.key}>
                            {index > 0 && <SelectSeparator />}
                            <SelectGroup>
                                <SelectLabel>{entry.label}</SelectLabel>
                                {entry.options.map(item)}
                            </SelectGroup>
                        </React.Fragment>
                    ) : (
                        item(entry)
                    ),
                )}
            </SelectContent>
        </Select>
    );
}

/**
 * 長清單：搜尋框固定在上、總數固定在下，中間捲動；下面還有時有一條看得見的「下面還有」。
 * 桌面是外框下方的浮層，手機（sm 以下）是從底部滑出的面板。鍵盤：上下、Home / End、Enter、Esc。
 * A long list: the search box stays on top, the total at the bottom, the middle scrolls, and a visible
 * "More below" strip shows while there is more. A popover under the box on desktop, a sheet from the
 * bottom edge on phones (below sm). Keys: arrows, Home / End, Enter, Esc.
 */
function LongSelect({ entries, options, selected, pick, placeholder, disabled, className, menuClassName, align = "start", name, required, wrapValue = false, ...triggerProps }: ViewProps) {
    const { t } = useI18n();
    const phone = useMediaQuery("(max-width: 639px)") === true;
    const [open, setOpen] = React.useState(false);
    const listId = React.useId();
    const boxRef = React.useRef<HTMLSpanElement>(null);
    const buttonRef = React.useRef<HTMLButtonElement>(null);
    // 關閉後焦點回到外框（Popover 這裡用的是 Anchor，不會自己送回來）。/ Focus goes back to the box on close (the popover uses an Anchor here, which does not do it by itself).
    const backToBox = (e: Event) => {
        e.preventDefault();
        buttonRef.current?.focus({ preventScroll: true });
    };
    const title = triggerProps["aria-label"] ?? t("ui.select.title");
    const choose = (next: string) => {
        setOpen(false);
        pick(next);
    };
    const box = (
        <span ref={boxRef} data-slot="select-box" className={cn("relative block h-9 text-sm", className)}>
            <button
                ref={buttonRef}
                type="button"
                role="combobox"
                aria-haspopup="listbox"
                aria-expanded={open}
                aria-controls={open ? listId : undefined}
                data-slot="select-trigger"
                data-state={open ? "open" : "closed"}
                data-placeholder={selected ? undefined : ""}
                disabled={disabled}
                className={cn(selectTriggerLook, boxClass, wrapValue && "py-1.5")}
                onClick={() => setOpen((was) => !was)}
                onKeyDown={(e) => {
                    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                        e.preventDefault();
                        setOpen(true);
                    }
                }}
                {...triggerProps}
            >
                <BoxFace options={options} wrap={wrapValue}>{selected ? <OptionFace option={selected} wrap={wrapValue} /> : placeholder}</BoxFace>
                <ChevronDownIcon className="size-4 opacity-60 transition-transform duration-150 group-data-[state=open]/select-trigger:rotate-180 motion-reduce:transition-none" />
            </button>
            {name && <input type="hidden" name={name} value={selected?.value ?? ""} required={required} />}
        </span>
    );
    const panel = <LongPanel listId={listId} entries={entries} total={options.length} selected={selected} choose={choose} phone={phone} title={title} />;

    if (phone) {
        return (
            <>
                {box}
                <DialogPrimitive.Root open={open} onOpenChange={setOpen}>
                    <DialogPortal>
                        <DialogOverlay />
                        <DialogPrimitive.Content
                            data-slot="select-content"
                            aria-describedby={undefined}
                            // 手機上不自動聚焦搜尋框：鍵盤一彈出來就蓋掉半個清單。/ No autofocus on phones: the keyboard would cover half the list at once.
                            onOpenAutoFocus={(e) => e.preventDefault()}
                            onCloseAutoFocus={backToBox}
                            className={cn(
                                "fixed inset-x-0 bottom-0 z-50 flex h-[min(85dvh,36rem)] flex-col overflow-hidden rounded-t-xl bg-popover pb-[env(safe-area-inset-bottom)] text-popover-foreground shadow-dialog outline-none",
                                "data-[state=open]:animate-sheet-up-show data-[state=closed]:animate-sheet-up-hide",
                                menuClassName,
                            )}
                        >
                            {panel}
                        </DialogPrimitive.Content>
                    </DialogPortal>
                </DialogPrimitive.Root>
            </>
        );
    }
    return (
        <Popover open={open} onOpenChange={setOpen}>
            <PopoverAnchor asChild>{box}</PopoverAnchor>
            <PopoverContent
                data-slot="select-content"
                align={align}
                collisionPadding={8}
                onCloseAutoFocus={backToBox}
                // 點外框是「收起來」：交給按鈕自己的 onClick，不然這裡關一次、按鈕又開一次。
                // A click on the box means "close": the button's own onClick does it, or this would close and the button reopen.
                onInteractOutside={(e) => { if (boxRef.current?.contains(e.target as Node)) e.preventDefault(); }}
                className={cn(
                    "flex max-h-[min(var(--radix-popover-content-available-height),26rem)] w-auto max-w-[min(var(--radix-popover-content-available-width),max(var(--radix-popover-trigger-width),28rem))] min-w-[max(var(--radix-popover-trigger-width),14rem)] flex-col overflow-hidden",
                    menuClassName,
                )}
            >
                {panel}
            </PopoverContent>
        </Popover>
    );
}

function LongPanel({ listId, entries, total, selected, choose, phone, title }: {
    listId: string;
    entries: SelectEntry[];
    total: number;
    selected: SelectOption | undefined;
    choose: (value: string) => void;
    phone: boolean;
    title: string;
}) {
    const { t } = useI18n();
    const [query, setQuery] = React.useState("");
    const shown = React.useMemo(() => filterEntries(entries, query), [entries, query]);
    const flat = React.useMemo(() => flatOptions(shown), [shown]);
    const [active, setActive] = React.useState(() => flat.findIndex((o) => o.key === selected?.key));
    const scroller = React.useRef<HTMLDivElement>(null);
    // 還沒捲到的選項有幾個；0 = 到底了。/ How many options are still below the fold; 0 = at the end.
    const [more, setMore] = React.useState(0);
    const optionId = (index: number) => `${listId}-${index}`;

    const measure = React.useCallback(() => {
        const el = scroller.current;
        if (!el) return;
        if (el.scrollHeight - el.scrollTop - el.clientHeight <= 8) return setMore(0);
        // 底部那段淡出（約 2rem 是實色）蓋住的也算沒看到。/ What the fade covers (about 2rem of it is solid) is not seen either.
        const fold = el.getBoundingClientRect().bottom - 28;
        let below = 0;
        // 露出不到一半的那一列也算「還沒看到」。/ A row less than half visible counts as not seen yet.
        for (const row of el.querySelectorAll<HTMLElement>('[role="option"]')) {
            const r = row.getBoundingClientRect();
            if (r.top + r.height / 2 > fold) below += 1;
        }
        setMore(Math.max(below, 1));
    }, []);
    // 打開時把選中的那一項捲到中間。/ On open the chosen option is scrolled to the middle.
    React.useLayoutEffect(() => {
        scroller.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "center" });
        measure();
    }, [measure]);
    // 浮層定位好、內容換了、視窗變了，高度都會變：跟著尺寸重量，不靠開啟當下那一次。
    // The height changes once the popover is placed, when the content changes and when the window does: measure on resize, not once at open.
    React.useEffect(() => {
        const el = scroller.current;
        if (!el || typeof ResizeObserver === "undefined") return;
        const ro = new ResizeObserver(measure);
        ro.observe(el);
        return () => ro.disconnect();
    }, [measure]);
    React.useEffect(() => {
        measure();
    }, [shown, measure]);

    const move = (index: number) => {
        setActive(index);
        document.getElementById(optionId(index))?.scrollIntoView({ block: "nearest" });
    };
    const onKeyDown = (e: React.KeyboardEvent) => {
        if (e.key === "ArrowDown") move(nextEnabled(flat, active, 1));
        else if (e.key === "ArrowUp") move(nextEnabled(flat, active, -1));
        else if (e.key === "Home") move(nextEnabled(flat, -1, 1));
        else if (e.key === "End") move(nextEnabled(flat, flat.length, -1));
        else if (e.key === "Enter") {
            // 輸入法選字中的 Enter 不算。/ Not the Enter that confirms an IME candidate.
            if (e.nativeEvent.isComposing) return;
            const option = flat[active] ?? (flat.length === 1 ? flat[0] : undefined);
            if (option && !option.disabled) choose(option.value);
        } else return;
        e.preventDefault();
    };

    let index = -1;
    const row = (option: SelectOption) => {
        index += 1;
        const i = index;
        const isSelected = option.key === selected?.key;
        return (
            <div
                key={option.key}
                id={optionId(i)}
                role="option"
                aria-selected={isSelected}
                aria-disabled={option.disabled || undefined}
                data-active={i === active || undefined}
                data-slot="select-item"
                onPointerMove={() => { if (!option.disabled && i !== active) setActive(i); }}
                onClick={() => { if (!option.disabled) choose(option.value); }}
                className={cn(
                    "relative flex w-full cursor-default items-center rounded-sm py-1.5 pr-8 pl-2.5 text-sm [overflow-wrap:anywhere] select-none pointer-coarse:min-h-11",
                    "data-[active]:bg-accent aria-disabled:opacity-50",
                    isSelected && "text-primary",
                )}
            >
                <OptionFace option={option} wrap />
                {isSelected && <CheckIcon aria-hidden className="absolute right-2 size-4 text-primary" />}
            </div>
        );
    };

    return (
        <>
            {phone && (
                <div className="flex shrink-0 items-center justify-between gap-2 pt-3 pr-2 pl-4">
                    <DialogPrimitive.Title className="min-w-0 truncate text-base text-foreground">{title}</DialogPrimitive.Title>
                    <DialogPrimitive.Close aria-label={t("common.close")} className="grid size-9 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground">
                        <XIcon className="size-4" />
                    </DialogPrimitive.Close>
                </div>
            )}
            {/* 搜尋列：沒有框也沒有底色，只是選單最上面的一行；總數寫在提示字裡，搜尋時右邊是「符合 / 全部」。
                The search row: no box and no fill, just the menu's first line; the total is in the placeholder, and while searching the right side says "matching / all". */}
            <div className="relative flex h-10 shrink-0 items-center border-b border-border pointer-coarse:h-12">
                <SearchIcon aria-hidden className="pointer-events-none absolute left-3.5 size-4 text-muted-foreground" />
                <input
                    type="search"
                    role="combobox"
                    aria-expanded
                    aria-controls={listId}
                    aria-activedescendant={active >= 0 ? optionId(active) : undefined}
                    aria-label={t("ui.select.search", { count: total })}
                    placeholder={t("ui.select.search", { count: total })}
                    autoComplete="off"
                    autoCorrect="off"
                    spellCheck={false}
                    autoFocus={!phone}
                    value={query}
                    onChange={(e) => {
                        setQuery(e.target.value);
                        setActive(e.target.value.trim() ? 0 : -1);
                        scroller.current?.scrollTo({ top: 0 });
                    }}
                    onKeyDown={onKeyDown}
                    // 16px 以下的輸入框，iOS 聚焦時會把整頁放大。/ iOS zooms the page when an input below 16px is focused.
                    className="h-full w-full min-w-0 bg-transparent pr-3 pl-10 text-sm text-foreground outline-none placeholder:text-muted-foreground pointer-coarse:text-base [&::-webkit-search-cancel-button]:appearance-none"
                />
                <span data-slot="select-count" aria-live="polite" className="shrink-0 pr-3.5 text-xs whitespace-nowrap text-muted-foreground tabular-nums">
                    {query.trim() ? t("ui.select.matching", { shown: flat.length, count: total }) : ""}
                </span>
            </div>
            <div className="relative flex min-h-0 flex-1 flex-col">
                <div ref={scroller} id={listId} role="listbox" aria-label={title} onScroll={measure} className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-1.5 [scrollbar-color:var(--color-border)_transparent] [scrollbar-width:thin]">
                    {entries.length === 0 ? (
                        <EmptyMenu />
                    ) : flat.length === 0 ? (
                        <NoMatch className="px-2.5 py-3">{t("ui.select.noMatch", { query: query.trim() })}</NoMatch>
                    ) : (
                        shown.map((entry, at) =>
                            isOptionGroup(entry) ? (
                                <div key={entry.key} role="group" aria-label={typeof entry.label === "string" ? entry.label : undefined}>
                                    {at > 0 && <div aria-hidden className="-mx-1.5 my-1.5 h-px bg-border" />}
                                    <div className="px-2.5 pt-2 pb-1 text-xs text-muted-foreground">{entry.label}</div>
                                    {entry.options.map(row)}
                                </div>
                            ) : (
                                row(entry)
                            ),
                        )
                    )}
                </div>
                {/* 下面還有：清單底部淡出，加一行「往下還有 N 項」；不是一條橫槓，也不切掉最後一列。
                    More below: the list fades out at the bottom under one line saying how many are left; not a bar, and it does not chop the last row. */}
                {more > 0 && (
                    <div className="pointer-events-none absolute inset-x-0 bottom-0 flex h-14 items-end justify-center rounded-b-lg bg-gradient-to-t from-popover from-50% to-transparent pb-1.5">
                        <button
                            type="button"
                            tabIndex={-1}
                            data-slot="select-more"
                            onClick={() => scroller.current?.scrollBy({ top: scroller.current.clientHeight * 0.8, behavior: "smooth" })}
                            className="pointer-events-auto inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-xs text-muted-foreground hover:text-foreground pointer-coarse:py-1.5"
                        >
                            <ChevronDownIcon aria-hidden className="size-3.5" />
                            {t("ui.select.more", { count: more })}
                        </button>
                    </div>
                )}
            </div>
        </>
    );
}
