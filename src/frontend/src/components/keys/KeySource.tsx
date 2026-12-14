/**
 * 「直接加入」與「金鑰群組授予」分開說：一行來源（直接加入 · 帳號 ＋ 群組 X 授予 · 帳號）、一顆依來源改字的按鈕
 * （直接加入 / 也直接加入 / 拿掉 / 取消直接加入），以及直接加入會比群組多開帳號時的確認。判斷在 `lib/keySource.ts`。
 * 金鑰詳細資訊的裝置清單與裝置面板的「你的金鑰」用整套；矩陣格子太密，只用確認（勾選框 = 直接加入，上方有圖例）。
 * "Added directly" and "granted by a key group" said apart: one source line, one button whose words follow the
 * source (add directly / also add directly / remove / undo direct add), and the confirmation when a direct add
 * would open accounts the group does not. The judgement is `lib/keySource.ts`. The key details' device list and
 * the device panel's "Your keys" use all of it; the matrix cells are too dense and use only the confirmation (the
 * tick = added directly, with a legend above).
 */
import React, { useEffect, useId, useRef, useState } from "react";
import { Layers, Loader2, Minus, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Popover, PopoverAnchor, PopoverContent } from "@/components/ui/popover";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { sameSource, type Coverage, type KeySource } from "@/lib/keySource";
import type { KeyTarget } from "@/types/keys";
import { TargetChips } from "./TargetChips";

/**
 * 名稱清單照語言的方式連起來：中文、日文用頓號（ListFormat 會寫成「deploy和pi」，和英數字黏在一起），英文 "Ops and Dev"。
 * Names joined the language's way: 、 in Chinese and Japanese (ListFormat gives "deploy和pi", glued to the Latin
 * names), "Ops and Dev" in English.
 */
export function useList() {
    const { locale } = useI18n();
    return (names: string[]) => {
        if (/^(zh|ja)/.test(locale)) return names.join("、");
        try {
            return new Intl.ListFormat(locale, { style: "long", type: "conjunction" }).format(names);
        } catch {
            return names.join(", ");
        }
    };
}

/** 「所有帳號」/「僅 root、pi」/「沒有你能用的帳號」。/ "all accounts" / "only root, pi" / "none of your accounts". */
function useCoverageText() {
    const { t } = useI18n();
    const list = useList();
    return (c: Coverage) => (c.all ? t("keys.source.allAccounts") : c.names.length ? t("keys.source.onlyAccounts", { accounts: list(c.names) }) : t("keys.source.noAccounts"));
}

/**
 * 來源一行。`directAccounts` 給了就取代直接加入那段的帳號文字（裝置面板放帳號選擇器）。
 * The source line. `directAccounts` replaces the direct part's account text (the device panel puts its picker there).
 */
export function SourceLine({ source, directAccounts, className }: { source: KeySource; directAccounts?: React.ReactNode; className?: string }) {
    const { t } = useI18n();
    const list = useList();
    const cover = useCoverageText();
    // 一般的行內文字（不是 flex）：窄的時候字自然折行，「＋」與群組圖示不會跟後面的字分開。
    // Plain inline text (not flex): it wraps word by word when narrow, so "＋" and the group icon stay with their words.
    return (
        <span className={cn("block min-w-0 text-xs leading-relaxed text-muted-foreground [overflow-wrap:anywhere]", className)}>
            {!source.direct && !source.group && t("keys.source.none")}
            {source.direct && (
                <span className="text-foreground/85">
                    {t("keys.source.direct")}
                    {"\u00a0"}
                    <span aria-hidden className="text-muted-foreground">·</span> {directAccounts ?? cover(source.direct)}
                </span>
            )}
            {source.direct && source.group && " "}
            {source.group && <GroupPart plus={!!source.direct} text={t("keys.source.group", { groups: list(source.groupNames) })} accounts={cover(source.group)} />}
        </span>
    );
}

/**
 * 群組那段：「＋」、圖示和第一個字綁在一起不換行，窄的時候它們不會落在上一行的行尾。
 * The group part: "＋", the icon and the first character never break apart, so they can't be left at a line's end.
 */
function GroupPart({ plus, text, accounts }: { plus: boolean; text: string; accounts: string }) {
    const [first = "", ...rest] = Array.from(text);
    return (
        <span>
            <span className="whitespace-nowrap">
                {plus && <span aria-hidden>＋ </span>}
                <Layers size={12} className="mr-1 inline-block align-[-0.125rem]" aria-hidden />
                {first}
            </span>
            {rest.join("")}
            {/* 「·」黏在前一個字後面，不會出現在行首。/ The "·" sticks to the word before it, never starting a line. */}
            {"\u00a0"}
            <span aria-hidden>·</span> {accounts}
        </span>
    );
}

/**
 * 「直接加入」的流程：會比群組多開帳號就先問。問的時候記下當時的來源（`shown`，淡出動畫時也還是那一份），之後
 * 資料一變（群組授予改了、換頁回來）這次詢問就作廢，不會拿舊的說明去送出。取消後焦點立刻回到原本的按鈕 /
 * 勾選框；確認後等 `busy` 結束（按鈕重新可按、勾選框重新掛上）再回去。
 * The "add directly" flow: ask first when it would open accounts the group does not. The source at the time of
 * asking is kept (`shown`, also while the popover fades out), and once the data changes (the grant changed, paging
 * back) that question is void, so an outdated explanation never sends anything. Cancel returns focus to the button
 * / checkbox at once; confirm does so once `busy` ends (the button enabled again, the checkbox mounted again).
 */
export function useDirectAdd(source: KeySource, add: () => void, busy: boolean) {
    const [asked, setAsked] = useState<KeySource | null>(null);
    const [shown, setShown] = useState<KeySource | null>(null);
    // 要把焦點還給的元素；用 state，ref callback 只在掛上 / 拿掉時呼叫。/ The element that gets focus back (state).
    const [returnEl, returnRef] = useState<HTMLElement | null>(null);
    // 確認後要還焦點：每次確認加一，讓 effect 一定跑一次（busy 不見得會變）。/ Bumped per confirm so the effect runs.
    const [refocusAfter, setRefocusAfter] = useState(0);
    const refocus = useRef(false);
    const wasOpen = useRef(false);
    // 這一個確認框的記號：還焦點時只認自己的（另一列剛打開的確認框不算）。/ This confirmation's own mark.
    const mark = useId();
    const open = asked !== null && source.kind === "group" && source.widens.length > 0 && sameSource(asked, source);
    // 來源變了：這次詢問作廢（render 時調整 state，不用 effect）。/ The source changed: the question is void.
    if (asked !== null && !open) setAsked(null);
    useEffect(() => {
        if (!refocus.current || busy || !returnEl) return;
        refocus.current = false;
        // 使用者已經移到別處就不搶；還停在淡出中的確認框裡（或已經掉到 body）就還回去。
        // Don't take focus from somewhere the person moved to; still inside the fading confirmation (or lost) = return it.
        const active = document.activeElement;
        if (!active || active === document.body || active.closest(`[data-widen-confirm="${CSS.escape(mark)}"]`)) returnEl.focus();
    }, [busy, returnEl, refocusAfter, mark]);
    // 來源變了、確認自己作廢時，焦點還在它裡面就還回去（取消 / 確認各自處理）。/ Voided by a source change: return focus too.
    useEffect(() => {
        if (wasOpen.current && !open && document.activeElement?.closest(`[data-widen-confirm="${CSS.escape(mark)}"]`)) returnEl?.focus();
        wasOpen.current = open;
    }, [open, returnEl, mark]);
    return {
        open,
        shown,
        mark,
        returnRef,
        request: () => {
            if (source.widens.length === 0) return add();
            setAsked(source);
            setShown(source);
        },
        cancel: () => {
            setAsked(null);
            returnEl?.focus();
        },
        confirm: () => {
            if (open) add();
            setAsked(null);
            refocus.current = true;
            setRefocusAfter((n) => n + 1);
        },
    };
}

/**
 * 確認的浮層，三處共用：定位在按鈕 / 勾選框旁邊（不撐開清單，所以不會留下空白，也不會同時開兩個）。焦點由這裡
 * 放到說明上、由 `useDirectAdd` 還回去；版面切換讓定位點消失時藏起來。
 * The confirmation popover the three places share: placed by the button / checkbox (the list does not grow, so no
 * gap is left behind and two cannot be open at once). Focus is put on its text here and returned by `useDirectAdd`;
 * hidden once its anchor is gone.
 */
export function WidenPopover({
    open,
    shown,
    mark,
    busy,
    deviceName,
    onCancel,
    onConfirm,
    align = "end",
    children,
}: {
    open: boolean;
    shown: KeySource | null;
    /** `useDirectAdd().mark`。 */
    mark: string;
    busy: boolean;
    deviceName: string;
    onCancel: () => void;
    onConfirm: () => void;
    align?: "start" | "end";
    /** 定位點（要能接 ref 的元素）。/ The anchor (an element that takes a ref). */
    children: React.ReactElement;
}) {
    const { t } = useI18n();
    return (
        <Popover open={open} onOpenChange={(o) => !o && onCancel()}>
            <PopoverAnchor asChild>{children}</PopoverAnchor>
            <PopoverContent
                align={align}
                className="w-[22rem] max-w-[calc(100vw-1.5rem)] p-0"
                hideWhenDetached
                aria-label={t("keys.source.widenTitle", { device: deviceName })}
                onOpenAutoFocus={(e) => {
                    // 放在說明上（不是確認鍵，免得接著按 Enter 就送出）；在 Radix 自己的時機做，對話框裡的焦點範圍
                    // 才不會把它拉回去。/ Onto the text (not the confirm button, so a following Enter sends nothing), at
                    // Radix's own moment so a dialog's focus scope keeps it there.
                    e.preventDefault();
                    (e.currentTarget as HTMLElement | null)?.querySelector<HTMLElement>("[data-widen-confirm]")?.focus();
                }}
                onCloseAutoFocus={(e) => e.preventDefault()}
            >
                {shown && <WidenConfirm className="ring-0" mark={mark} source={shown} busy={busy} deviceName={deviceName} onCancel={onCancel} onConfirm={onConfirm} />}
            </PopoverContent>
        </Popover>
    );
}

/**
 * 金鑰在這台各帳號上的狀態。已到期的金鑰不會裝到任何帳號（Telepy 會拿掉它），所以寫「已到期」而不是「沒有允許的
 * 帳號」；只有我在這台真的一個帳號都不能用時才說「沒有允許的帳號」；其他沒有狀態的情況（群組在這台沒給帳號）
 * 來源那一行已經說了，這裡不再重複。
 * A key's state per account here. An expired key goes into no account (Telepy takes it off), so it says "expired",
 * not "no allowed accounts"; that one is only for when I may use no account here at all; other empty cases (a group
 * granting none of my accounts here) are already said by the source line.
 */
export function PlacementState({
    targets,
    online,
    expired,
    allowedCount,
    unchosen = [],
    compact = false,
    className,
}: {
    targets: KeyTarget[];
    online: boolean;
    expired: boolean;
    allowedCount: number;
    unchosen?: string[];
    compact?: boolean;
    className?: string;
}) {
    const { t } = useI18n();
    // 有實際的安裝狀態就以它為準（續期後頁面上的 `expired` 可能還是舊的）。/ Real per-account state wins (`expired` may be stale after a renewal).
    if (expired && targets.length === 0) return <span className={cn("text-[0.75rem] text-muted-foreground", className)}>{t("keys.here.expired")}</span>;
    if (targets.length === 0 && unchosen.length === 0) {
        return allowedCount === 0 ? <span className={cn("text-[0.75rem] text-muted-foreground", className)}>{t("keys.status.noAccounts")}</span> : null;
    }
    return <TargetChips targets={targets} online={online} unchosen={unchosen} compact={compact} className={className} />;
}

/**
 * 依來源改字的按鈕：沒有 → 直接加入；只有群組 → 也直接加入；只有直接 → 拿掉；兩者 → 取消直接加入（群組的留著）。
 * 無障礙名稱以看得到的字開頭，再補金鑰和裝置。
 * The button whose words follow the source: none → add directly; group only → also add directly; direct only →
 * remove; both → undo the direct add (the group's stays). Its accessible name starts with the visible words.
 */
export function DirectAction({
    source,
    busy,
    keyName,
    deviceName,
    onAdd,
    onRemove,
    className,
    ref,
    disabled = false,
}: {
    source: KeySource;
    busy: boolean;
    /** 別的操作進行中（資料還沒重讀）：先別讓人按。/ Another change is in flight (data not re-read yet). */
    disabled?: boolean;
    keyName: string;
    deviceName: string;
    onAdd: () => void;
    onRemove: () => void;
    className?: string;
    ref?: React.Ref<HTMLButtonElement>;
}) {
    const { t } = useI18n();
    const list = useList();
    const cover = useCoverageText();
    const groups = list(source.groupNames);
    const adding = source.kind === "none" || source.kind === "group";
    const label = { none: "keys.source.add", group: "keys.source.addAlso", direct: "keys.source.remove", both: "keys.source.removeDirect" } as const;
    // 群組在這台什麼帳號都沒給時，取消直接加入就等於拿掉，不說「仍會授予」。/ With nothing granted here, undoing = removing.
    const groupKeeps = !!source.group && (source.group.all || source.group.names.length > 0);
    const tip =
        source.kind === "group"
            ? t("keys.source.addAlsoTip", { groups })
            : source.kind === "both" && source.group && groupKeeps
              ? t("keys.source.removeDirectTip", { groups, accounts: cover(source.group) })
              : undefined;
    const Icon = busy ? Loader2 : adding ? Plus : Minus;
    const action = t(label[source.kind]);
    return (
        <Button
            ref={ref}
            type="button"
            variant="ghost"
            size="xs"
            disabled={busy || disabled}
            onClick={adding ? onAdd : onRemove}
            title={tip}
            aria-label={t("keys.source.actionAria", { action, key: keyName, device: deviceName })}
            className={cn(adding ? "text-primary hover:text-primary" : "text-muted-foreground hover:text-foreground", className)}
        >
            <Icon className={cn(busy && "animate-spin")} aria-hidden /> {action}
        </Button>
    );
}

/**
 * 直接加入會比群組多開帳號時的確認：說群組給了哪些、多出哪些、群組授予結束後仍會留著。焦點先放在說明上（見
 * `WidenPopover`），確認鍵在忙的時候停用。
 * The confirmation when a direct add opens accounts the group does not: what the group grants, what would be added,
 * and that it outlives the group grant. Focus starts on its text (see `WidenPopover`); the confirm button is
 * disabled while busy.
 */
export function WidenConfirm({
    mark,
    source,
    busy = false,
    deviceName,
    onConfirm,
    onCancel,
    className,
}: {
    mark: string;
    source: KeySource;
    busy?: boolean;
    deviceName: string;
    onConfirm: () => void;
    onCancel: () => void;
    className?: string;
}) {
    const { t } = useI18n();
    const list = useList();
    const id = useId();
    const groups = list(source.groupNames);
    const extra = list(source.widens);
    // 句子本身已經寫「只授予」，這裡只放帳號名稱；一個都沒給時換一句。/ The sentence says "only": names only; none = another sentence.
    const granted = source.group && !source.group.all ? source.group.names : [];
    return (
        <div
            data-widen-confirm={mark}
            tabIndex={-1}
            role="group"
            aria-labelledby={`${id}-title`}
            aria-describedby={`${id}-body`}
            className={cn("rounded-md bg-surface px-3 py-2.5 text-xs ring-1 ring-inset ring-border outline-none focus-visible:ring-2 focus-visible:ring-ring/60", className)}
        >
            <p id={`${id}-title`} className="text-sm text-foreground">{t("keys.source.widenTitle", { device: deviceName })}</p>
            <p id={`${id}-body`} className="mt-1 leading-relaxed text-muted-foreground">
                {granted.length > 0 ? t("keys.source.widenBody", { groups, granted: list(granted), extra }) : t("keys.source.widenBodyNone", { groups, extra })}
            </p>
            <div className="mt-2 flex flex-wrap justify-end gap-1.5">
                <Button type="button" variant="ghost" size="sm" onClick={onCancel}>
                    {t("common.cancel")}
                </Button>
                <Button type="button" size="sm" onClick={onConfirm} disabled={busy} aria-describedby={`${id}-body`}>
                    {t("keys.source.widenConfirm")}
                </Button>
            </div>
        </div>
    );
}
