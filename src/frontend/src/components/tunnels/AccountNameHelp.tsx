"use client";

/**
 * 裝置帳號名稱欄位下面的錯誤（裝置帳號對話框、建立精靈共用）：帳號名稱是裝置上既有的名稱、不是使用者取的，所以平常不顯示
 * 規則，只有打了不能用的字才說哪裡不行，旁邊「為什麼？」說明這個名稱會被寫進每個人的 ssh config。規則在
 * `lib/accountName.ts`（有測試、與後端同一份）。另外 `AccountNameChip`：規則之前就在的、不能用的名稱在清單上的提醒。
 * The error under a device account name field (the accounts dialog and the create wizard). An account name is the
 * device's own, not something people invent, so the rule shows only when a character is refused, with a "Why?" that
 * says the name is written into everyone's ssh config. The rule lives in `lib/accountName.ts` (tested, the same as
 * the backend's). `AccountNameChip` flags a name from before the rule that can't be used.
 */
import React from "react";
import { HelpCircle, TriangleAlert } from "lucide-react";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useI18n } from "@/lib/i18n";
import { ACCOUNT_PROBLEM_KEY, accountNameProblem, accountNameUsable, badAccountChars } from "@/lib/accountName";

/** 名稱（已 trim）的錯誤訊息；`null` = 沒問題（空字串交給「必填」）。/ The error for a trimmed name, or null (empty is "required"). */
export function useAccountNameError(): (name: string) => string | null {
    const { t } = useI18n();
    return (name: string) => {
        const problem = accountNameProblem(name);
        if (!problem || problem === "account_empty") return null;
        if (problem === "account_chars") return t("accountName.err.chars", { chars: badAccountChars(name).slice(0, 6).join(" ") });
        return t(ACCOUNT_PROBLEM_KEY[problem]);
    };
}

function WhyRule() {
    const { t, tn } = useI18n();
    const code = (s: string) => <code className="font-mono text-foreground">{s}</code>;
    return (
        <Popover>
            <PopoverTrigger asChild>
                <button type="button" className="inline-flex items-center gap-0.5 rounded-sm text-xs text-muted-foreground underline underline-offset-2 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
                    <HelpCircle size={12} aria-hidden />
                    {t("accountName.why")}
                </button>
            </PopoverTrigger>
            <PopoverContent align="start" className="w-80 space-y-2 p-3 text-xs leading-relaxed">
                <p className="text-sm text-foreground">{t("accountName.whyTitle")}</p>
                <ul className="list-disc space-y-1.5 pl-4 text-muted-foreground marker:text-border">
                    <li>{tn("accountName.why1", { config: code("~/.ssh/config"), user: code("User <name>") })}</li>
                    <li>{tn("accountName.why2", { chars: code("' \" ; | %") })}</li>
                    <li>{tn("accountName.why3", { win: code("John Doe"), domain: code("CORP\\alice") })}</li>
                </ul>
                <p className="text-muted-foreground">{t("accountName.whySource")}</p>
            </PopoverContent>
        </Popover>
    );
}

/** 欄位下面那一行：有錯才出現。/ The line under the field; shown only when the name is refused. */
export function AccountNameHelp({ value, id }: { value: string; id?: string }) {
    const check = useAccountNameError();
    const error = check(value.trim());
    if (!error) return null;
    return (
        <p id={id} role="alert" className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-destructive">
            <span>{error}</span>
            <WhyRule />
        </p>
    );
}

/** 規則之前就在的、不能用的名稱：產生的 ssh config 與腳本不會有它。/ A name from before the rule: left out of generated configs and scripts. */
export function AccountNameChip({ name }: { name: string }) {
    const { t } = useI18n();
    if (accountNameUsable(name)) return null;
    return (
        <span className="inline-flex items-center gap-1 rounded-sm bg-warning/12 px-1.5 py-px text-xs text-warning" title={t("accountName.old.chipHint")}>
            <TriangleAlert size={13} aria-hidden /> {t("accountName.old.chip")}
        </span>
    );
}
