/**
 * 建立精靈各步驟共用的小元件：步驟標題、底部導覽、可複製的單行指令、分段切換、可展開區塊。
 * Small pieces shared by the wizard steps: step heading, footer navigation, copyable one-line command,
 * segmented toggle and a disclosure block.
 */
"use client";

import React, { useState } from "react";
import { Check, ChevronDown, ChevronLeft, Copy, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";

export function StepHeading({ title, subtitle }: { title: React.ReactNode; subtitle?: React.ReactNode }) {
    return (
        <div className="space-y-1">
            <h2 className="text-xl font-semibold tracking-tight text-foreground">{title}</h2>
            {subtitle && <p className="text-sm leading-relaxed text-muted-foreground">{subtitle}</p>}
        </div>
    );
}

/** `start` = 左下角，給「取消」這類往回走的動作；`onBack` 優先。/ `start` = bottom left, for a step back such as
 *  Cancel; `onBack` wins. */
export function StepFooter({ onBack, start, children }: { onBack?: () => void; start?: React.ReactNode; children?: React.ReactNode }) {
    const { t } = useI18n();
    return (
        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-5">
            {onBack ? (
                <Button type="button" variant="ghost" onClick={onBack}>
                    <ChevronLeft /> {t("common.back")}
                </Button>
            ) : (start || <span />)}
            <div className="flex flex-wrap items-center gap-2 empty:hidden">{children}</div>
        </div>
    );
}

/** 取消一行還沒用掉的指令：紅底白字，放左下角（取消 = 往回走的那一側）。/ Cancel a command not yet used: solid red,
 *  bottom left (the side a step back goes). Labels may wrap at 320 px / 130 %. */
export function CancelButton({ onClick, children }: { onClick: () => void; children: React.ReactNode }) {
    return (
        <Button
            type="button"
            variant="destructive"
            className={cn(
                "h-auto min-h-9 max-w-full py-1.5 whitespace-normal",
                // 深色的 --destructive 太亮，白字只有 3:1：填色壓暗到 4.5:1 以上。/ Dark --destructive is too light for
                // white text (3:1): a darker fill keeps it above 4.5:1.
                "dark:bg-[color-mix(in_oklab,var(--destructive)_68%,black)] dark:hover:bg-[color-mix(in_oklab,var(--destructive)_58%,black)]",
                // 預設的 25% 外框在卡片上看不見：實心紅框加間隔。/ The default 25 % ring is invisible on the card: a solid ring with a gap.
                "focus-visible:ring-2 focus-visible:ring-destructive focus-visible:ring-offset-2 focus-visible:ring-offset-card",
            )}
            onClick={onClick}
        >
            <X /> {children}
        </Button>
    );
}

/** 等寬字行內程式碼。/ Inline monospace code. */
export function Code({ children, className }: { children: React.ReactNode; className?: string }) {
    return <code className={cn("rounded bg-muted px-1 py-0.5 font-mono text-[0.85em] text-foreground", className)}>{children}</code>;
}

export function useCopy(timeout = 1600) {
    // 記的是複製了哪一段：同一格換了指令，就不再是「已複製」。/ What was copied, not just that something was: when the same box
    // shows another command, that one has not been.
    const [value, setValue] = useState<string | null>(null);
    const copy = (text: string) => {
        navigator.clipboard?.writeText(text).then(() => {
            setValue(text);
            // 只收掉自己那一次：期間又複製了別的就不動它。/ Ends its own time only, not that of something copied since.
            setTimeout(() => setValue((now) => (now === text ? null : now)), timeout);
        }).catch(() => undefined);
    };
    return { copied: value !== null, value, copy };
}

/** 單行指令 + 複製鈕（短指令用；長腳本用 CodeBlock）。/ One-line command with a copy button (short commands; long scripts use CodeBlock). */
export function CopyLine({ value, className }: { value: string; className?: string }) {
    const { t } = useI18n();
    const { value: last, copy } = useCopy();
    const copied = last === value;
    return (
        <div className={cn("flex min-w-0 items-center gap-1 rounded-lg border border-border bg-background/70 py-1 pl-3 pr-1", className)}>
            <span className="select-none font-mono text-xs text-muted-foreground" aria-hidden>$</span>
            <code className="min-w-0 flex-1 overflow-x-auto whitespace-nowrap font-mono text-xs text-foreground [scrollbar-width:none]">{value}</code>
            <button
                type="button"
                onClick={() => copy(value)}
                className="inline-flex h-7 shrink-0 items-center gap-1 rounded-md px-2 text-xs text-muted-foreground transition-colors hover:bg-muted hover:text-foreground"
                aria-label={t("ui.copyToClipboard")}
            >
                {copied ? <Check size={13} className="text-primary" /> : <Copy size={13} />}
                <span className="hidden sm:inline">{copied ? t("common.copied") : t("common.copy")}</span>
            </button>
        </div>
    );
}

/** 這一頁的主角那行指令：整行折行顯示、看得到全部，複製的仍是原本的一行；複製鈕有字，手機上佔滿一列。
 *  The page's one command: wrapped so all of it shows, copied as the one line it is; the button has a label and takes a
 *  row of its own on phones. */
export function CommandBox({ value }: { value: string }) {
    const { t } = useI18n();
    const { value: last, copy } = useCopy();
    const copied = last === value;
    return (
        <div className="@container rounded-xl border border-border bg-background/70 p-3">
            <div className="flex flex-col gap-3 @md:flex-row @md:items-start">
                <code className="min-w-0 flex-1 font-mono text-sm leading-relaxed break-all text-foreground">{value}</code>
                <Button type="button" size="sm" className="shrink-0" onClick={() => copy(value)}>
                    {copied ? <Check /> : <Copy />} {copied ? t("common.copied") : t("common.copy")}
                </Button>
            </div>
        </div>
    );
}

export function Segmented<T extends string>({ value, options, onChange, ariaLabel, wrap = false }: {
    value: T;
    options: { value: T; label: React.ReactNode }[];
    onChange: (v: T) => void;
    ariaLabel: string;
    /** 選項多時：放不下的整個換到下一行，不擠在同一行斷字。/ With many options: one that does not fit goes to the next row
     * whole, instead of all sharing one row and breaking inside words. */
    wrap?: boolean;
}) {
    // 不超過外層寬度：放不下時標籤換行，不會凸出卡片（日文 360 px 的「ダウンロードして検査してから実行」凸出過）；
    // 放得下時跟以前一樣單行；比一個字還窄時在字中間斷，不疊到隔壁。/ Never wider than its container: a label wraps
    // when the row does not fit, instead of sticking out of the card (Japanese at 360 px did); one line as before
    // when it fits; narrower than a word, it breaks inside the word rather than spilling into the next segment.
    return (
        <div className={cn("inline-flex max-w-full rounded-lg border border-border bg-muted/40 p-0.5", wrap && "flex-wrap")} role="group" aria-label={ariaLabel}>
            {options.map((o) => (
                <button
                    key={o.value}
                    type="button"
                    aria-pressed={value === o.value}
                    onClick={() => onChange(o.value)}
                    className={cn(
                        "inline-flex min-h-7 min-w-0 items-center justify-center gap-1.5 rounded-md px-2.5 py-1 text-center text-xs font-medium leading-snug transition-colors [overflow-wrap:anywhere]",
                        value === o.value ? "bg-background text-foreground shadow-sm ring-1 ring-border" : "text-muted-foreground hover:text-foreground"
                    )}
                >
                    {o.label}
                </button>
            ))}
        </div>
    );
}

/** 可展開的次要內容（完整腳本、SSH config…）。/ Collapsible secondary content (full script, SSH config…). */
export function Disclosure({ title, icon, onOpen, children, defaultOpen = false }: {
    title: React.ReactNode;
    icon?: React.ReactNode;
    onOpen?: () => void;
    children: React.ReactNode;
    defaultOpen?: boolean;
}) {
    const [open, setOpen] = useState(defaultOpen);
    return (
        <div className="rounded-xl border border-border bg-background/50">
            <button
                type="button"
                aria-expanded={open}
                onClick={() => {
                    if (!open) onOpen?.();
                    setOpen((v) => !v);
                }}
                className="flex w-full items-center gap-2 rounded-xl px-3.5 py-2.5 text-left text-sm font-medium text-foreground transition-colors hover:bg-muted/50"
            >
                {icon && <span className="text-muted-foreground">{icon}</span>}
                <span className="flex-1">{title}</span>
                <ChevronDown size={16} className={cn("text-muted-foreground transition-transform", open && "rotate-180")} />
            </button>
            {open && <div className="border-t border-border p-3.5">{children}</div>}
        </div>
    );
}

/** 欄位下方的錯誤訊息。/ Field error text. */
export function FieldError({ children, id }: { children?: React.ReactNode; id?: string }) {
    if (!children) return null;
    return <p id={id} role="alert" className="text-xs text-destructive">{children}</p>;
}

/**
 * 不再需要時平順收起，不是瞬間消失：上面的東西一下子不見，下面正在看的進度會整個往上跳。`children` 要自己帶下方間距（收起時
 * 一起收掉），外層就不要再用 space-y。
 * Folds away when it is no longer needed instead of vanishing: when something above disappears at once, the progress being
 * watched below jumps. `children` bring their own space below (it folds with them), so the parent adds none.
 */
export function FoldAway({ open, children }: { open: boolean; children: React.ReactNode }) {
    return (
        <div
            inert={!open}
            className={cn(
                "grid transition-[grid-template-rows,opacity,visibility] duration-500 ease-in-out motion-reduce:transition-none",
                open ? "grid-rows-[1fr] opacity-100" : "invisible grid-rows-[0fr] opacity-0"
            )}
        >
            <div className={cn("min-h-0 min-w-0", !open && "overflow-hidden")}>{children}</div>
        </div>
    );
}
