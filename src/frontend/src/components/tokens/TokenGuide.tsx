"use client";

/**
 * 建立 token 對話框權限地圖的 ⓘ：用圖說權限怎麼運作，字很少、不用捲動（1440×900 一眼看完）。
 * 1. 每個權限在哪一站作用：一排五站（拿 token 的程式 ─ Telepy ─ 裝置 ─ 區網 ─ 網際網路），代號列在各站下面，
 *    最下面一行短註解（Telepy：不登入裝置；裝置：以帳號登入；後兩站合一句：裝置的 sshd 代為往外連、不開 shell）。
 *    容器窄的時候改成直排的精簡列。
 * 2. 代理的目的地清單：兩條細的路——清單上的通到 postgres:5432；不在清單上的停在 Telepy，裝置碰不到。
 * 3. 這種 token 是誰的（一句）。
 * 只用直線；狀態色用 success / destructive / warning，不用 primary。
 * The ⓘ on the token dialogs' permission map: how permissions work, in pictures, with few words and no scrolling
 * (one look at 1440×900).
 * 1. Where each permission acts: one row of five stops (the program holding the token ─ Telepy ─ the device ─ its
 *    network ─ the internet), codes under each stop, and one line of short notes (Telepy: no device login; device:
 *    logs in as the account; the last two share one: the device's sshd connects onward, no shell). A narrow
 *    container gets compact rows instead.
 * 2. The proxy's destination list: two thin lanes — a listed destination reaches postgres:5432; anything else stops
 *    at Telepy and never reaches the device.
 * 3. Whose token it is (one line).
 * Straight lines only; states use success / destructive / warning, never primary.
 */
import React from "react";
import { Check, Globe, HardDrive, Info, Laptop, Network, Server, X, type LucideIcon } from "lucide-react";
import { TelepyGlyph } from "@/components/brand/TelepyGlyph";
import { Modal } from "@/components/ui/Modal";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { scopeMap } from "@/lib/scopeMap";
import { cn } from "@/lib/utils";

const ALL_PERSONAL = ["tunnels:read", "tunnels:join", "tunnels:share", "tunnels:delete", "tunnels:manage", "ssh:exec", "ssh:files", "network:scan", "browser:use", "proxy:use"];
// 通道 token 沒有 network:scan（掃描要 owner / ADMIN）。/ No network:scan for a tunnel token (scans need owner or ADMIN).
const ALL_MACHINE = ["tunnels:read", "ssh:exec", "ssh:files", "browser:use", "proxy:use"];

/** 一站的方塊：Telepy 用品牌方塊，過了裝置的用警告色。/ A stop's tile: the brand tile for Telepy, the warning tone past the device. */
function Tile({ icon: Icon, brand, tone = "plain", size = "md" }: { icon?: LucideIcon; brand?: boolean; tone?: "plain" | "beyond" | "refused" | "off"; size?: "md" | "sm" }) {
    return (
        <span
            className={cn(
                "relative z-10 grid shrink-0 place-items-center rounded-lg",
                size === "md" ? "size-9" : "size-7",
                brand
                    ? "bg-brand-gradient text-white"
                    : tone === "beyond"
                      ? "bg-warning text-warning-foreground"
                      : tone === "off"
                        ? "border border-dashed border-border bg-card text-muted-foreground"
                        : "bg-foreground text-background",
                tone === "refused" && "ring-2 ring-destructive ring-offset-2 ring-offset-surface",
            )}
            aria-hidden
        >
            {brand ? <TelepyGlyph size={size === "md" ? 20 : 16} /> : Icon ? <Icon size={size === "md" ? 17 : 14} /> : null}
        </span>
    );
}

function Codes({ codes, center }: { codes: readonly string[]; center?: boolean }) {
    return (
        <span className={cn("flex flex-wrap gap-1", center && "justify-center")}>
            {codes.map((c) => (
                <code key={c} translate="no" className="whitespace-nowrap rounded-sm bg-muted px-1 font-mono text-[0.6875rem] leading-[1.125rem] text-foreground/85">
                    {c}
                </code>
            ))}
        </span>
    );
}

interface Station {
    id: string;
    icon?: LucideIcon;
    brand?: boolean;
    label: string;
    codes: string[];
    beyond?: boolean;
}

/**
 * 一排五站（寬）或直排的列（窄）。線從上一站的方塊中心畫到這一站的方塊中心。
 * Five stops in a row (wide) or rows (narrow). Each line runs from the previous tile's centre to this one's.
 */
function Stations({ stations, notes }: { stations: Station[]; notes: { telepy: string; device: string; beyond: string } }) {
    const lineInto = (s: Station) => (s.beyond ? "border-warning" : "border-foreground/40");
    return (
        <div className="@container">
            {/* 寬：一排。/ Wide: one row. */}
            <div className="hidden @2xl:block">
                <ol className="grid grid-cols-5">
                    {stations.map((s, i) => (
                        <li key={s.id} className="relative flex min-w-0 flex-col items-center gap-1.5 px-1 text-center" data-station={s.id}>
                            {i > 0 && <span className={cn("absolute right-1/2 top-[1.125rem] w-full border-t-2", lineInto(s))} aria-hidden />}
                            <Tile icon={s.icon} brand={s.brand} tone={s.beyond ? "beyond" : "plain"} />
                            <span className="text-sm leading-snug text-foreground">{s.label}</span>
                            <Codes codes={s.codes} center />
                        </li>
                    ))}
                </ol>
                {/* 一行短註解：Telepy、裝置各一句，後兩站合一句（上面一條括線）。/ One line of notes: Telepy and the device one each, the last two share one under a bracket. */}
                <div className="mt-2.5 grid grid-cols-5 text-center text-xs leading-snug text-muted-foreground">
                    <span className="col-start-2 px-1">{notes.telepy}</span>
                    <span className="px-1">{notes.device}</span>
                    <span className="col-span-2 mx-3 border-t-2 border-warning/60 px-1 pt-1.5 text-warning">{notes.beyond}</span>
                </div>
            </div>
            {/* 窄：直排的列，註解跟在名稱後面。/ Narrow: rows, the note after the name. */}
            <ol className="@2xl:hidden">
                {stations.map((s, i) => {
                    const note = s.id === "telepy" ? notes.telepy : s.id === "device" ? notes.device : s.id === "lan" ? notes.beyond : null;
                    return (
                        <li key={s.id} className="relative flex min-w-0 items-start gap-2.5 py-1">
                            {i < stations.length - 1 && <span className={cn("absolute left-[1.125rem] top-[1.375rem] h-full -translate-x-1/2 border-l-2", lineInto(stations[i + 1]))} aria-hidden />}
                            <Tile icon={s.icon} brand={s.brand} tone={s.beyond ? "beyond" : "plain"} />
                            <span className="min-w-0 flex-1 space-y-1 pt-0.5">
                                <span className="block text-sm leading-snug text-foreground">
                                    {s.label}
                                    {note && <span className={cn("ml-2 text-xs", s.beyond ? "text-warning" : "text-muted-foreground")}>{note}</span>}
                                </span>
                                <Codes codes={s.codes} />
                            </span>
                        </li>
                    );
                })}
            </ol>
        </div>
    );
}

type LaneState = "ok" | "refused" | "off";

/**
 * 一條細的路：小方塊 + 下面的名稱，方塊之間一條線（通 = 實線、沒到 = 虛線）。容器窄的時候改成直排。
 * A thin lane: small tiles with their names below and a line between (reached = solid, not reached = dashed). Rows
 * when the container is narrow.
 */
function Lane({ nodes, verdict }: { nodes: { icon?: LucideIcon; brand?: boolean; label: string; state: LaneState }[]; verdict: { ok: boolean; text: string } }) {
    const line = (s: LaneState) => (s === "off" ? "border-dashed border-border" : "border-success");
    return (
        <div className="@container rounded-lg border border-border bg-surface px-3 py-2.5">
            <div className="flex flex-col gap-2 @lg:flex-row @lg:items-center @lg:gap-4">
                <span className={cn("inline-flex shrink-0 items-center gap-1.5 text-xs @lg:w-32", verdict.ok ? "text-success" : "text-destructive")}>
                    {verdict.ok ? <Check size={14} aria-hidden /> : <X size={14} aria-hidden />}
                    {verdict.text}
                </span>
                <ol className="flex min-w-0 flex-1 flex-col @lg:flex-row @lg:items-start">
                    {nodes.map((n, i) => (
                        <li key={i} className="relative flex min-w-0 items-center gap-2 py-1.5 @lg:flex-1 @lg:flex-col @lg:gap-1 @lg:py-0 @lg:text-center">
                            {/* 寬：從上一個方塊中心橫向畫過來；窄：往下一個方塊直的畫下去。/ Wide: across from the previous tile; narrow: down to the next one. */}
                            {i > 0 && <span className={cn("absolute right-1/2 top-3.5 hidden w-full border-t-2 @lg:block", line(n.state))} aria-hidden />}
                            {i < nodes.length - 1 && <span className={cn("absolute left-3.5 top-1/2 h-full -translate-x-1/2 border-l-2 @lg:hidden", line(nodes[i + 1].state))} aria-hidden />}
                            <Tile icon={n.icon} brand={n.brand} size="sm" tone={n.state === "off" ? "off" : n.state === "refused" ? "refused" : "plain"} />
                            <span className={cn("whitespace-nowrap text-xs", n.state === "off" ? "text-muted-foreground" : n.state === "refused" ? "text-destructive" : "text-foreground")}>{n.label}</span>
                        </li>
                    ))}
                </ol>
            </div>
        </div>
    );
}

export function TokenGuide({ kind, isOpen, onClose }: { kind: "personal" | "machine"; isOpen: boolean; onClose: () => void }) {
    const { t, tn } = useI18n();
    const code = (s: string) => (
        <code key={s} className="font-mono text-[0.75rem] text-foreground">
            {s}
        </code>
    );
    const m = scopeMap(kind === "personal" ? ALL_PERSONAL : ALL_MACHINE);
    const stations: Station[] = [
        { id: "from", icon: Laptop, label: t(kind === "personal" ? "tokens.reach.from" : "machineTokens.lane.machineFrom"), codes: [] },
        { id: "telepy", brand: true, label: "Telepy", codes: m.telepy.codes },
        { id: "device", icon: HardDrive, label: t(kind === "personal" ? "tokens.guide.yourDevices" : "tokens.guide.theDevice"), codes: m.device.codes },
        { id: "lan", icon: Network, label: t("machineTokens.reach.lan"), codes: m.lan.codes, beyond: true },
        { id: "internet", icon: Globe, label: t("machineTokens.reach.internet"), codes: m.internet.codes, beyond: true },
    ];
    return (
        <Modal
            isOpen={isOpen}
            onClose={onClose}
            title={t("tokens.guide.title")}
            icon={<Info />}
            size="3xl"
            footer={
                <Button type="button" variant="outline" onClick={onClose}>
                    {t("common.close")}
                </Button>
            }
        >
            <div className="space-y-6">
                <section>
                    <h3 className="mb-3 text-sm text-foreground">{t("tokens.guide.whereTitle")}</h3>
                    <Stations stations={stations} notes={{ telepy: t("tokens.guide.noteTelepy"), device: t("tokens.guide.noteDevice"), beyond: t("tokens.guide.noteBeyond") }} />
                </section>

                <section>
                    <h3 className="text-sm text-foreground">{t("tokens.guide.destTitle")}</h3>
                    <p className="mb-2.5 text-xs leading-relaxed text-muted-foreground">{tn("tokens.guide.destBody", { code: code("proxy:use") })}</p>
                    <div className="space-y-2">
                        <Lane
                            verdict={{ ok: true, text: t("tokens.guide.onList") }}
                            nodes={[
                                { icon: Laptop, label: t("tokens.guide.program"), state: "ok" },
                                { brand: true, label: "Telepy", state: "ok" },
                                { icon: HardDrive, label: t("tokens.guide.theDevice"), state: "ok" },
                                { icon: Server, label: "postgres:5432", state: "ok" },
                            ]}
                        />
                        <Lane
                            verdict={{ ok: false, text: t("tokens.guide.notOnList") }}
                            nodes={[
                                { icon: Laptop, label: t("tokens.guide.program"), state: "ok" },
                                { brand: true, label: t("tokens.guide.refusedHere"), state: "refused" },
                                { icon: HardDrive, label: t("tokens.guide.theDevice"), state: "off" },
                                { icon: Globe, label: "google.com:443", state: "off" },
                            ]}
                        />
                    </div>
                    <p className="mt-2 text-xs leading-relaxed text-muted-foreground">
                        {kind === "personal" ? tn("tokens.guide.destNot", { browser: code("browser:use"), scan: code("network:scan") }) : tn("tokens.guide.destNotMachine", { browser: code("browser:use") })}
                    </p>
                </section>

                <p className="border-t border-border pt-3 text-sm leading-relaxed text-muted-foreground">{t(kind === "personal" ? "tokens.guide.personal" : "tokens.guide.machine")}</p>
            </div>
        </Modal>
    );
}
