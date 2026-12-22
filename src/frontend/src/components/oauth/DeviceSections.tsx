"use client";

/**
 * 用代碼登入 CLI 的核可頁（`/oauth/device`）的區塊：輸入代碼、防釣魚的提醒（每一步、每種樣子都在）、請求的標題（電腦名稱是
 * 對方自己報的，明說 Telepy 沒辦法確認）、代碼 + 請求從哪裡來 vs 你在哪裡（不同時標出來）、CLI 登入的上限、結果。
 * 權限、通道與決定列跟同意頁共用（`ConsentChoices` / `DecisionBar`）。
 * Blocks of the page that approves a CLI sign-in with a code (`/oauth/device`): the code entry, the anti-phishing
 * warning (on every step, in every look), the request's heading (the computer name is self-declared, and the page says
 * Telepy can't check it), the code next to where the request came from vs where you are (marked when they differ), the
 * CLI sign-in limit and the result. Scopes, tunnels and the decision bar are the consent page's (`ConsentChoices` /
 * `DecisionBar`).
 */
import React, { useLayoutEffect, useRef } from "react";
import Link from "next/link";
import { CircleCheck, CircleX, MapPin, Monitor, ShieldCheck, TriangleAlert } from "lucide-react";
import { AppTile } from "@/components/oauth/ConnectFlow";
import { AccountRow } from "@/components/oauth/ConsentSections";
import { ConsentChoices, DecisionBar, type ChoicesActions, type ChoicesState } from "@/components/oauth/ConsentScreen";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { Input } from "@/components/ui/input";
import type { CodeError } from "@/hooks/useDeviceConsent";
import type { DevicePlace, DeviceRequest } from "@/lib/deviceCode";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/** 名稱給外框用：CLI 的流程面板與圖示。/ The name the frame gets, so it shows the CLI's flow panel and icon. */
export const DEVICE_APP_NAME = "telepy CLI";

/**
 * 要執行的指令（等寬）：只在空白處換行，`--device` 不會斷在 `--` 後面；整段不換行的話 360 px + 放大字級時會超出卡片。
 * The command to run (monospace): it wraps only at its spaces, so `--device` never breaks after `--`; keeping it all on
 * one line would overflow the card at 360 px with a larger display size.
 */
export function DeviceCommand() {
    return (
        <code className="rounded-sm bg-muted px-1 py-px font-mono text-[0.9em] text-foreground">
            telepy login <span className="whitespace-nowrap">&lt;url&gt;</span> <span className="whitespace-nowrap">--device</span>
        </code>
    );
}

/** 防釣魚：只有自己剛執行 telepy login、代碼在自己螢幕上才繼續。/ Anti-phishing: continue only for your own telepy login. */
export function PhishingWarning({ className }: { className?: string }) {
    const { t } = useI18n();
    return (
        <Callout tone="warning" title={t("oauth.device.warnTitle")} className={className}>
            {t("oauth.device.warnBody")}
        </Callout>
    );
}

function Spinner() {
    return <span className="size-5 animate-spin rounded-full border-2 border-primary-foreground border-t-transparent" aria-hidden />;
}

/**
 * 第一步：輸入代碼。一個欄位，自動轉大寫、自動加連字號，貼上帶空白 / 連字號的也行；8 個合法字母前「繼續」不能按。
 * Step one: the code. One field, upper case and the dash added as you type, pastes with spaces / dashes accepted;
 * Continue stays off until there are 8 valid letters.
 */
export function CodeEntry({
    code,
    letters,
    canLookup,
    looking,
    error,
    onInput,
    onSubmit,
}: {
    code: string;
    /** 有代碼不會用的字。/ A character no code uses. */
    letters: boolean;
    canLookup: boolean;
    looking: boolean;
    error: CodeError | null;
    /** 回傳格式化後游標該在的位置。/ Returns where the caret goes after formatting. */
    onInput: (raw: string, caret: number) => number;
    onSubmit: () => void;
}) {
    const { t, tn } = useI18n();
    const input = useRef<HTMLInputElement>(null);
    const caret = useRef<number | null>(null);
    // 重新格式化後把游標放回同一個字後面（中間改字不會跳到最後）。/ Put the caret back after the same character.
    useLayoutEffect(() => {
        const el = input.current;
        if (el && caret.current !== null && document.activeElement === el) el.setSelectionRange(caret.current, caret.current);
        caret.current = null;
    }, [code]);
    const hintId = "device-code-hint";
    const errorId = "device-code-error";
    return (
        <div>
            <header className="flex items-start gap-3">
                <AppTile appName={DEVICE_APP_NAME} />
                <div className="min-w-0">
                    <h1 className="text-2xl font-semibold tracking-tight break-words text-foreground">{t("oauth.device.enterTitle")}</h1>
                    <p className="mt-0.5 text-sm text-muted-foreground">{t("oauth.device.enterBody")}</p>
                </div>
            </header>

            {/* @container：代碼的字級跟著欄寬（rem，所以也跟著顯示大小），窄卡片 + 放大字級時不會被切掉。
                @container: the code's size follows the field's width (in rem, so the display size too), never cut off. */}
            <form
                className="@container mt-6 space-y-2"
                onSubmit={(e) => {
                    e.preventDefault();
                    onSubmit();
                }}
            >
                <label htmlFor="device-code" className="block text-sm text-foreground">
                    {t("oauth.device.codeLabel")}
                </label>
                <Input
                    id="device-code"
                    ref={input}
                    value={code}
                    onChange={(e) => {
                        caret.current = onInput(e.target.value, e.target.selectionStart ?? e.target.value.length);
                    }}
                    placeholder="XXXX-XXXX"
                    // 查詢中不能改（回來的答案一定是畫面上這組代碼的）；readOnly 而不是 disabled，焦點留在欄位上。
                    // Can't be edited during a lookup (the answer is always for the code on screen); readOnly, not
                    // disabled, so focus stays in the field.
                    readOnly={looking}
                    aria-busy={looking || undefined}
                    autoFocus
                    autoComplete="off"
                    autoCapitalize="characters"
                    autoCorrect="off"
                    spellCheck={false}
                    enterKeyHint="go"
                    aria-invalid={letters || !!error || undefined}
                    aria-describedby={error ? `${errorId} ${hintId}` : hintId}
                    className="h-14 text-center font-mono text-xl tracking-[0.1em] md:text-xl @2xs:text-2xl @2xs:tracking-[0.18em] @2xs:md:text-2xl"
                />
                <p id={hintId} className={cn("text-xs leading-relaxed", letters ? "text-destructive" : "text-muted-foreground")}>
                    {letters ? t("oauth.device.problemLetters") : t("oauth.device.codeHint")}
                </p>
                {error && (
                    <Callout tone="danger" id={errorId} role="alert">
                        {"key" in error ? tn(error.key, { command: <DeviceCommand /> }) : error.text}
                    </Callout>
                )}
                <Button type="submit" className="mt-2 h-11 w-full font-semibold" disabled={!canLookup}>
                    {looking ? (
                        <>
                            <Spinner />
                            <span className="sr-only">{t("oauth.device.checking")}</span>
                        </>
                    ) : (
                        t("oauth.device.continue")
                    )}
                </Button>
            </form>

            <PhishingWarning className="mt-6" />
            <p className="mt-4 text-xs leading-relaxed text-muted-foreground">{tn("oauth.device.whereCode", { command: <DeviceCommand /> })}</p>
        </div>
    );
}

/** IP · 地點（沒有的就不寫）。/ IP · place (whichever is known). */
function PlaceLine({ place, time }: { place: DevicePlace; time?: string }) {
    const { t } = useI18n();
    return (
        <span className="[overflow-wrap:anywhere]">
            <span className="font-mono">{place.ip ?? t("oauth.device.unknownAddress")}</span>
            {place.place && <span> · {place.place}</span>}
            {time && <span className="tabular-nums"> · {time}</span>}
        </span>
    );
}

/**
 * 代碼再出現一次 + 請求從哪裡來 vs 你在哪裡。`same_address`：false = 不同 → 警告色並說明（透過 SSH 很正常，但沒執行就
 * 拒絕）；true = 完全同一個 IP → 打勾；null = 有一邊不知道 → 什麼都不說（不打勾、不警告）。
 * The code once more, and where the request came from vs where you are. `same_address`: false = different → marked
 * and explained (normal over SSH, but deny if you didn't run it); true = the very same IP → a check mark; null = one
 * side unknown → nothing either way (no check mark, no warning).
 */
export function DeviceOrigin({ request }: { request: DeviceRequest }) {
    const { t, locale } = useI18n();
    const { device } = request;
    const time = (iso: string) => {
        const d = new Date(iso);
        return Number.isNaN(d.getTime()) ? "" : d.toLocaleTimeString(locale, { timeStyle: "short" });
    };
    const differ = device.same_address === false;
    const same = device.same_address === true;
    const expires = time(device.expires_at);
    return (
        <div className="@container overflow-hidden rounded-lg border border-border">
            <div className="flex flex-wrap items-end justify-between gap-x-4 gap-y-1 bg-surface px-3.5 py-3">
                <div className="min-w-0">
                    <p className="text-xs text-muted-foreground">{t("oauth.device.codeLabel")}</p>
                    <p className="font-mono text-2xl tracking-[0.1em] text-foreground @2xs:text-3xl @2xs:tracking-[0.14em]" data-testid="device-code-again">
                        {request.user_code}
                    </p>
                </div>
                {expires && <p className="text-xs text-muted-foreground tabular-nums">{t("oauth.device.expiresAt", { time: expires })}</p>}
                <p className="basis-full text-xs text-muted-foreground">{t("oauth.device.matchHint")}</p>
            </div>
            <dl className="divide-y divide-border border-t border-border text-sm">
                <div className={cn("flex items-start gap-2.5 px-3.5 py-2.5", differ && "bg-warning/8")}>
                    {differ ? <TriangleAlert size={16} className="mt-0.5 shrink-0 text-warning" aria-hidden /> : <Monitor size={16} className="mt-0.5 shrink-0 text-muted-foreground" aria-hidden />}
                    <div className="min-w-0 flex-1">
                        <dt className="text-xs text-muted-foreground">{t("oauth.device.from")}</dt>
                        <dd className="text-foreground">
                            <PlaceLine place={device.from} time={time(device.requested_at)} />
                        </dd>
                    </div>
                </div>
                <div className="flex items-start gap-2.5 px-3.5 py-2.5">
                    <MapPin size={16} className="mt-0.5 shrink-0 text-muted-foreground" aria-hidden />
                    <div className="min-w-0 flex-1">
                        <dt className="text-xs text-muted-foreground">{t("oauth.device.you")}</dt>
                        <dd className="text-foreground">
                            <PlaceLine place={device.you} />
                        </dd>
                    </div>
                </div>
            </dl>
            {(differ || same) && (
                <p className={cn("flex items-start gap-1.5 border-t border-border px-3.5 py-2 text-xs leading-relaxed", differ ? "text-warning" : "text-muted-foreground")} data-testid="device-address-note">
                    {same && <CircleCheck size={13} className="mt-0.5 shrink-0" aria-hidden />}
                    {differ ? t("oauth.device.differentAddress") : t("oauth.device.sameAddress")}
                </p>
            )}
        </div>
    );
}

export interface DeviceFormState extends ChoicesState {
    request: DeviceRequest;
    submitting: boolean;
    canApprove: boolean;
    stepUpError: string | null;
}

export interface DeviceFormActions extends ChoicesActions {
    switchAccount: () => void;
    approve: () => void;
    deny: () => void;
}

/**
 * 第二步：請求。標題、提醒、代碼與來源、帳號、權限、通道、上限、決定列。
 * Step two: the request. Heading, warning, code and origin, account, scopes, tunnels, the limit, the decision bar.
 */
export function DeviceRequestForm({ state, actions, surface }: { state: DeviceFormState; actions: DeviceFormActions; surface: "background" | "card" }) {
    const { t, tn } = useI18n();
    const { request, submitting, canApprove, stepUpError } = state;
    const host = request.cli?.host ?? "";
    // 上限：核可後會多一個；超過就說最久沒用的那個會登出（代碼登入不提供「取代這台電腦先前的登入」：電腦名稱沒辦法確認）。
    // The limit: one more after approving; over it, the least recently used goes (no "replace the earlier sign-in from
    // this computer" for code sign-ins: the computer name can't be checked).
    const cliOver = !!request.cli && request.cli.signed_in + 1 > request.cli.limit;
    return (
        <div>
            <header className="flex items-start gap-3">
                <AppTile appName={DEVICE_APP_NAME} />
                <div className="min-w-0">
                    <h1 className="text-2xl font-semibold tracking-tight break-words text-foreground">{t("oauth.device.requestTitle")}</h1>
                    <p className="mt-0.5 text-sm text-muted-foreground [overflow-wrap:anywhere]">
                        {host ? tn("oauth.device.hostNote", { host: <code className="rounded-sm bg-muted px-1.5 py-px font-mono text-foreground">{host}</code> }) : t("oauth.device.noHost")}
                    </p>
                </div>
            </header>

            <PhishingWarning className="mt-4" />

            <div className="mt-4">
                <DeviceOrigin request={request} />
            </div>

            <div className="mt-6">
                <AccountRow username={request.user.username} onSwitch={actions.switchAccount} disabled={submitting} />
            </div>

            <div className="mt-8">
                <ConsentChoices scopes={request.scopes} state={state} actions={actions} cli />
            </div>

            <div className="mt-8 space-y-2 text-xs leading-relaxed text-muted-foreground">
                <p>{request.cli ? t("oauth.cli.limitNote", { count: request.cli.signed_in, limit: request.cli.limit }) : t("oauth.cli.sessionNote")}</p>
                {cliOver && request.cli && <p className="text-warning">{t("oauth.cli.limitFull", { limit: request.cli.limit })}</p>}
                {request.reauth?.required && (
                    <p className="flex items-start gap-1.5">
                        <ShieldCheck size={14} className="mt-px shrink-0" aria-hidden />
                        {t("oauth.reauthHint")}
                    </p>
                )}
            </div>

            <DecisionBar
                state={state}
                total={request.scopes.length}
                surface={surface}
                submitting={submitting}
                canApprove={canApprove}
                stepUpError={stepUpError}
                approveLabel={t("oauth.device.approve")}
                onDeny={actions.deny}
                onApprove={actions.approve}
            />
        </div>
    );
}

/**
 * 第三步：已核可（回終端機，幾秒內完成）/ 已拒絕（沒有登入任何東西，可以輸入另一組代碼）。
 * Step three: approved (back to the terminal, done in a few seconds) / denied (nothing signed in; enter another code).
 */
export function DeviceResult({ approved, onAnother }: { approved: boolean; onAnother: () => void }) {
    const { t } = useI18n();
    return (
        <div className="space-y-6" role="status">
            <div className="flex items-start gap-3">
                <span
                    className={cn(
                        "grid size-11 shrink-0 place-items-center rounded-xl border",
                        approved ? "border-success/30 bg-success/10 text-success" : "border-border bg-surface text-muted-foreground"
                    )}
                >
                    {approved ? <CircleCheck size={22} aria-hidden /> : <CircleX size={22} aria-hidden />}
                </span>
                <div className="min-w-0">
                    <h1 className="text-2xl font-semibold tracking-tight text-foreground">{approved ? t("oauth.device.approvedTitle") : t("oauth.device.deniedTitle")}</h1>
                    <p className="mt-2 text-sm leading-relaxed text-muted-foreground">{approved ? t("oauth.device.approvedBody") : t("oauth.device.deniedBody")}</p>
                </div>
            </div>
            {approved ? (
                <p className="text-center text-sm text-muted-foreground">
                    {t("oauth.manageLater")}{" "}
                    <Link href="/tunnels/api?tab=cli" className="text-primary underline-offset-4 hover:underline">
                        {t("oauth.cli.manage")}
                    </Link>
                </p>
            ) : (
                <Button variant="outline" className="h-11 w-full" onClick={onAnother}>
                    {t("oauth.device.another")}
                </Button>
            )}
        </div>
    );
}
