"use client";

/**
 * 逐步設定的「可以加入的機器」：一排小標籤（像素圖示 + 名稱），沒有腳本的（OpenWrt）會標出要用一行指令；點一下看細節
 * （一行指令怎麼裝、逐步有哪些腳本、能不能走網頁 port、需要什麼），並可直接切到一行指令、選好那種裝置。一行指令那邊的
 * 裝置是真的選項（`JoinDevicePicker`），不用這排。資料在 `lib/devicePlatforms.ts`（跟 `join_install.sh` 一致）。
 * The step-by-step mode's "works on" row: small chips (pixel icon + name); those without a script (OpenWrt) say to use
 * the one command. A click shows the details (how the one command installs, which scripts fit, whether the web port
 * works, what is needed) and can switch to the one command with that device chosen. There, the devices are a real choice
 * (`JoinDevicePicker`), so the row is not shown.
 */
import React, { useState } from "react";
import { Check, Minus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Modal, ModalShell, MoreBelow } from "@/components/ui/Modal";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { PLATFORMS, type JoinSupport, type Platform, type PlatformId, type ScriptKind, type WebHelper } from "@/lib/devicePlatforms";
import type { TranslationKey } from "@/locales/en";
import { PLATFORM_NAME, PLATFORM_NEEDS, PlatformIcon } from "./DevicePlatform";

const WEB_TEXT: Record<WebHelper, TranslationKey> = {
    "carrier-or-python": "platforms.via.httpLong",
    carrier: "platforms.via.httpCarrier",
    no: "platforms.via.httpNo",
};

const JOIN_TEXT: Record<JoinSupport, TranslationKey> = {
    service: "platforms.join.service",
    loop: "platforms.join.loop",
    task: "platforms.join.task",
    container: "platforms.join.container",
    untested: "platforms.join.untested",
    no: "platforms.join.no",
};

const SCRIPT_NAME: Record<ScriptKind, TranslationKey> = {
    service: "wizard.connect.service",
    autossh: "wizard.connect.autossh",
    ssh: "wizard.connect.ssh",
    docker: "wizard.connect.docker",
    compose: "wizard.connect.compose",
    windows: "wizard.connect.windows",
};

function Yes({ ok, children }: { ok: boolean; children: React.ReactNode }) {
    return (
        <span className={cn("inline-flex items-start gap-1.5", ok ? "text-foreground/85" : "text-muted-foreground")}>
            {ok ? <Check size={13} className="mt-0.5 shrink-0 text-success" aria-hidden /> : <Minus size={13} className="mt-0.5 shrink-0" aria-hidden />}
            <span>{children}</span>
        </span>
    );
}

/** 標籤在上、內容在下（彈出框很窄，兩欄會把字擠斷）。/ Label above value; two columns squeeze the narrow popover. */
function Row({ label, children }: { label: string; children: React.ReactNode }) {
    return (
        <div className="space-y-1 py-2">
            <dt className="text-xs text-muted-foreground">{label}</dt>
            <dd className="min-w-0 break-words">{children}</dd>
        </div>
    );
}

/** 一種機器的細節（彈出框與手機的面板共用）。/ One machine's details, shared by the popover and the phone sheet. */
function PlatformDetails({ p }: { p: Platform }) {
    const { t } = useI18n();
    return (
        <div className="space-y-3 text-sm">
            <dl className="divide-y divide-border rounded-lg border border-border bg-surface px-3">
                <Row label={t("platforms.oneCommand")}>
                    <Yes ok={p.join !== "no"}>{t(JOIN_TEXT[p.join])}</Yes>
                </Row>
                <Row label={t("platforms.stepByStep")}>
                    <Yes ok={p.scripts.length > 0}>{p.scripts.length > 0 ? p.scripts.map((s) => t(SCRIPT_NAME[s])).join(" · ") : t("platforms.noScripts")}</Yes>
                </Row>
                <Row label={t("platforms.waysIn")}>
                    <span className="flex flex-col gap-0.5">
                        <Yes ok>{t("platforms.via.sshLong")}</Yes>
                        <Yes ok={p.web !== "no"}>{t(WEB_TEXT[p.web])}</Yes>
                    </span>
                </Row>
            </dl>
            <p className="text-xs leading-relaxed text-muted-foreground max-sm:text-sm max-sm:leading-relaxed">{t(PLATFORM_NEEDS[p.id])}</p>
        </div>
    );
}

function PlatformChip({ p, onCommand }: { p: Platform; onCommand: (id: PlatformId) => void }) {
    const { t } = useI18n();
    const [open, setOpen] = useState(false);
    // 窄的或矮的（橫放的手機）畫面：晶片上下都放不下這些字，改用對話框（窄的是從底部滑出的面板）。
    // Narrow or short (a phone on its side) screens have no room for this above or below the chip: a dialog instead
    // (a bottom sheet when narrow).
    const small = useMediaQuery("(max-width: 639.98px), (max-height: 499.98px)") === true;
    const ok = p.scripts.length > 0;
    const name = (
        <span className="flex items-center gap-2.5">
            <PlatformIcon id={p.id} size={32} />
            <span>{t(PLATFORM_NAME[p.id])}</span>
        </span>
    );
    const toCommand = !ok && (
        <Button variant="outline" size={small ? "default" : "sm"} className="w-full" onClick={() => onCommand(p.id)}>
            {t("platforms.switchCommand")}
        </Button>
    );
    return (
        <Popover open={open && !small} onOpenChange={setOpen}>
            <PopoverTrigger asChild>
                <button
                    type="button"
                    aria-expanded={open}
                    className={cn(
                        // 一個晶片自己一行還放不下時（320 px、130 %）字換行，不凸出。/ A chip alone on a line that still does not fit
                        // (320 px at 130 %) wraps its words instead of sticking out.
                        "inline-flex max-w-full items-center gap-1.5 rounded-md border px-2 py-1 text-left text-sm transition-colors hover:border-foreground/30 [&>*:first-child]:shrink-0",
                        ok ? "border-border bg-card text-foreground" : "border-dashed border-border text-muted-foreground"
                    )}
                >
                    <PlatformIcon id={p.id} size={18} />
                    <span>{t(PLATFORM_NAME[p.id])}</span>
                    {!ok && <span className="text-xs text-muted-foreground">· {t("platforms.useCommand")}</span>}
                </button>
            </PopoverTrigger>
            {small ? (
                // 外框用 ModalShell：關掉時焦點回到這個晶片，跟彈出框一樣。/ Framed by ModalShell: on close focus returns to this chip, as with the popover.
                <ModalShell open={open} onClose={() => setOpen(false)} size="md" fixedHeight={false} entry={p.id}>
                    <Modal isOpen onClose={() => setOpen(false)} title={name} footer={toCommand || undefined}>
                        <PlatformDetails p={p} />
                    </Modal>
                </ModalShell>
            ) : (
                // 按鈕在捲動區外面，視窗矮的時候也一直看得到。/ The button stays outside the scroll area, in view in a short window too.
                <PopoverContent align="start" className="flex w-[min(27rem,calc(100vw-1.5rem))] flex-col overflow-hidden">
                    <div className="min-h-0 overflow-y-auto overscroll-contain p-4">
                        <div className="mb-3 text-base text-foreground">{name}</div>
                        <PlatformDetails p={p} />
                        <MoreBelow className="-bottom-4 from-popover via-popover/85" />
                    </div>
                    {toCommand && <div className="shrink-0 border-t border-border px-4 py-3">{toCommand}</div>}
                </PopoverContent>
            )}
        </Popover>
    );
}

export function SupportedDevices({ onCommand }: { onCommand: (id: PlatformId) => void }) {
    const { t } = useI18n();
    return (
        // 每個寬度都換行、全部看得到：手機上原本一列橫向捲動，半個晶片露在邊緣，看起來像被切掉（2026-12-17）。
        // Wraps at every width, all chips in view: on phones it used to be one sideways-scrolling row whose half-shown
        // last chip looked cut off (2026-12-17).
        <div className="flex flex-wrap items-center gap-1.5" role="group" aria-label={t("platforms.title")}>
            <span className="mr-1 shrink-0 text-xs text-muted-foreground">{t("platforms.title")}</span>
            {PLATFORMS.map((p) => (
                <PlatformChip key={p.id} p={p} onCommand={onCommand} />
            ))}
        </div>
    );
}
