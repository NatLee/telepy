"use client";

/**
 * 建立通道 token 時的路徑圖「這把 token 到得了哪裡」（由上往下一條直線）：
 *   外部系統 ─ Telepy ─ 這條通道的裝置（以哪個帳號登入 / 只看狀態）┄ 裝置的區網 ┄ 網際網路
 * 前三站一定到；裝置那一站寫以哪個帳號登入、在上面做什麼（指令 / 檔案 / 只轉發不開 shell）；
 * 後兩站要勾了會往外連的 scope 才到（警告色），沒勾是虛線 +「到不了」。跟著表單即時變：帳號、勾的
 * scope。每一站都是固定的兩行，所以勾選不會讓它變高。對話框寬的時候放在表單右邊一欄（勾的時候一直看得到），
 * 窄的時候放在權限清單下面。狀態來自 `lib/machineTokens.machineReach`（有測試）；只用直線。
 * The create dialog's path diagram, "Where this token can reach", one straight line from top to bottom: the external
 * system ─ Telepy ─ the tunnel's device (which account and what it does there: commands / files / forwarding only, no
 * shell — or status only) ┄ the device's network ┄ the
 * internet. The first three stops are always reached; the last two only with a scope that goes on from the device
 * (warning tone), else a dashed line and "Not reachable". It follows the form live (the account, the ticked scopes);
 * every stop is two fixed lines, so ticking never makes it taller. In a wide dialog it sits in a column beside the
 * form (in view while ticking), in a narrow one under the permission list. States come from
 * `lib/machineTokens.machineReach` (tested); straight lines only.
 */
import React from "react";
import { Globe, HardDrive, Network, Server, type LucideIcon } from "lucide-react";
import { TelepyGlyph } from "@/components/brand/TelepyGlyph";
import { useI18n } from "@/lib/i18n";
import { machineReach } from "@/lib/machineTokens";
import { deviceUses } from "@/lib/scopeWhere";
import { cn } from "@/lib/utils";

type Tone = "always" | "on" | "off";

function Stop({ icon: Icon, brand, title, sub, tone, first, testId }: { icon?: LucideIcon; brand?: boolean; title: string; sub: string; tone: Tone; first?: boolean; testId: string }) {
    return (
        <li className="relative flex min-w-0 items-center gap-2.5 py-1.5" data-testid={testId} data-reach={tone}>
            {/* 從上一站的中心到這一站的中心；方塊蓋在線上。/ From the previous stop's centre to this one's; the tiles sit on the line. */}
            {!first && <span className={cn("absolute bottom-1/2 left-4 h-full -translate-x-1/2 border-l-2", tone === "always" ? "border-foreground/40" : tone === "on" ? "border-warning" : "border-dashed border-border")} aria-hidden />}
            <span
                className={cn(
                    "relative z-10 grid size-8 shrink-0 place-items-center rounded-lg",
                    brand ? "bg-brand-gradient text-white" : tone === "on" ? "bg-warning text-warning-foreground" : tone === "off" ? "border border-dashed border-border bg-surface text-muted-foreground" : "bg-foreground text-background",
                )}
                aria-hidden
            >
                {brand ? <TelepyGlyph size={18} /> : Icon ? <Icon size={16} /> : null}
            </span>
            <span className="min-w-0 flex-1">
                <span className={cn("block text-sm leading-snug [overflow-wrap:anywhere]", tone === "off" ? "text-muted-foreground" : "text-foreground")}>{title}</span>
                <span className={cn("block text-xs leading-snug [overflow-wrap:anywhere]", tone === "on" ? "text-warning" : "text-muted-foreground")}>{sub}</span>
            </span>
        </li>
    );
}

/**
 * 同一張圖給兩種 token：通道 token（一條通道、一個帳號）與個人 token（你的通道、你在每台上能用的帳號）。
 * One diagram for both kinds: a tunnel token (one tunnel, one account) and a personal token (your tunnels, the accounts
 * you may use on each).
 */
export function TokenReach({
    from,
    deviceTitle,
    account,
    scopes,
    className,
}: {
    from: string;
    deviceTitle: string;
    /** 通道 token 的帳號（"" = 還沒選）；null = 個人 token：以你在每台裝置上的帳號。/ A tunnel token's account ("" = none yet); null = a personal token, as your accounts. */
    account: string | null;
    scopes: readonly string[];
    className?: string;
}) {
    const { t, locale } = useI18n();
    const reach = machineReach(scopes);
    // 裝置這一站：以哪個帳號登入、在上面做什麼（指令、檔案、轉發）；只有轉發時明說不開 shell。
    // The device stop: which account, and what happens there (commands, files, forwarding); forwarding alone says no shell.
    const uses = deviceUses(scopes);
    const list = new Intl.ListFormat(locale, { style: "long", type: "conjunction" }).format(uses.map((u) => t(`machineTokens.reach.use.${u}` as const)));
    const forwardOnly = uses.length === 1 && uses[0] === "forwarding";
    const deviceSub =
        reach.device !== "login"
            ? t("machineTokens.reach.viewOnly")
            : account === null
              ? forwardOnly
                  ? t("tokens.reach.forwardOnly")
                  : t("tokens.reach.deviceDoes", { list })
              : !account
                ? t("machineTokens.reach.pickAccount")
                : forwardOnly
                  ? t("machineTokens.reach.forwardOnly", { account })
                  : t("machineTokens.reach.deviceDoes", { account, list });
    const beyond = (on: boolean) => (on ? t("machineTokens.reach.yes") : t("machineTokens.reach.no"));
    return (
        <figure className={cn("rounded-lg border border-border bg-surface p-3", className)} data-testid="machine-reach">
            <figcaption className="mb-1.5 text-sm text-foreground">{t("machineTokens.reach.title")}</figcaption>
            <ol>
                <Stop first testId="reach-system" icon={Server} title={from} sub={t("machineTokens.reach.holds")} tone="always" />
                <Stop testId="reach-telepy" brand title="Telepy" sub={t("machineTokens.reach.checks")} tone="always" />
                <Stop testId="reach-device" icon={HardDrive} title={deviceTitle} sub={deviceSub} tone="always" />
                <Stop testId="reach-lan" icon={Network} title={t("machineTokens.reach.lan")} sub={beyond(reach.lan)} tone={reach.lan ? "on" : "off"} />
                <Stop testId="reach-internet" icon={Globe} title={t("machineTokens.reach.internet")} sub={beyond(reach.internet)} tone={reach.internet ? "on" : "off"} />
            </ol>
            <p className="mt-1.5 border-t border-border pt-2 text-xs leading-relaxed text-muted-foreground">{t("machineTokens.reach.hint")}</p>
        </figure>
    );
}

export function MachineReach({ tunnelName, account, scopes, className }: { tunnelName: string; account: string; scopes: readonly string[]; className?: string }) {
    const { t } = useI18n();
    return <TokenReach from={t("machineTokens.lane.machineFrom")} deviceTitle={tunnelName} account={account} scopes={scopes} className={className} />;
}
