/**
 * 通道卡片：上半是這條通道，整塊點了就進通道頁面——名稱（旁邊是已釘選的圖釘、紅色的主機金鑰警示與「幾項待處理」記號）與狀態、
 * 外網與內網 IP 一行、我的關係 + 分享 + 誰在用一行，右上角是「更多」選單；下半是一條細線隔開的開啟按鈕，點這裡不會換頁。
 * 「更多」不放在開啟按鈕旁邊：那會讓每顆按鈕窄 10px，246px 寬的卡片上日文的「デスクトップ」就被截掉。
 * 跟清單列放的是同一批東西：埠、作業系統、連線方式、延遲、說明、標籤都在通道頁面（以前一張卡堆到十幾個小框，還有兩行說明
 * 與一顆埠轉發按鈕；埠轉發在「更多」選單裡）。平的卡片：髮絲線邊框、hover 只加深邊框與名稱底線，沒有色條、光暈或位移。
 * Tunnel card: the upper part is the tunnel and a click anywhere on it opens the tunnel's page — the name (with the
 * pin once pinned, the red host-key alert and the "N to check" marker) and the status, one line of public and LAN IP,
 * one line of my relation + sharing + who is using it, and "More" in the top right corner; below a hairline sit the
 * open buttons, which never navigate. "More" is not beside the open buttons: that made each one 10px narrower, and on
 * a 246px card the Japanese 「デスクトップ」 was cut. It holds what the list row holds: port, OS, way in, latency, description and labels live on the
 * tunnel's page (a card used to stack a dozen chips, two lines of description and a port-forwarding button, which is
 * in "More"). Flat: hairline border, hover only firms the border and underlines the name — no accent bar, glow or lift.
 */
import React from "react";
import Link from "next/link";
import { tunnelPageUrl } from "@/lib/tunnelPage";
import { ChevronRight, Server } from "lucide-react";
import { Tunnel, TunnelActionHandlers } from "@/types/tunnel";
import { TunnelActions } from "@/components/tunnels/TunnelActions";
import { TunnelOpenButtons } from "@/components/tunnels/TunnelOpenButtons";
import { HEALTH_TILE, TunnelAccessBadges, TunnelLastSeen, TunnelStatusPill } from "@/components/tunnels/TunnelStatus";
import { liveHealth } from "@/lib/tunnelHealth";
import { TunnelEndpointChip, TunnelLanChip } from "@/components/tunnels/TunnelEndpoint";
import { HostKeyAlert } from "@/components/tunnels/HostKeyAlert";
import { TunnelRowNotes } from "@/components/tunnels/TunnelRowNotes";
import { TunnelPresenceButton } from "@/components/tunnels/TunnelPresence";
import { PinButton } from "@/components/tunnels/TunnelTags";
import { useRowLink } from "@/hooks/useRowLink";
import { cn } from "@/lib/utils";

interface TunnelCardProps extends TunnelActionHandlers {
    tunnel: Tunnel;
    isActive: boolean;
    sharedCount: number;
}

/** 卡片上的一行安靜文字：放不下就折行。/ One line of quiet text on the card, wrapping when it doesn't fit. */
const LINE = "flex flex-wrap items-center gap-x-2.5 leading-5";

export function TunnelCard({ tunnel, isActive, sharedCount, ...actions }: TunnelCardProps) {
    const health = liveHealth(tunnel, isActive);
    const href = tunnelPageUrl(tunnel.id);
    const open = useRowLink(href);
    return (
        <article
            data-refresh-item
            {...open}
            className="group relative flex h-full cursor-pointer flex-col overflow-hidden rounded-xl border border-border bg-card shadow-card transition-[border-color] duration-150 hover:border-foreground/25"
        >
            {/* 上半：整塊都能點（名稱仍是真的連結，給鍵盤與右鍵）。/ Upper part: all of it opens the page (the name stays a real link). */}
            <div className="group/open flex flex-1 flex-col gap-2.5 p-4 pb-3 transition-colors hover:bg-surface/50">
                {/* 名稱至少留 10rem：狀態放不下時換到下一行（820px 時名稱曾被擠到只剩「gl-…」）。
                    The name keeps 10rem: the status moves to the next line when it doesn't fit (at 820px the name was cut to "gl-…"). */}
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 pr-7">
                    <div className={cn("grid size-9 shrink-0 place-items-center rounded-md border transition-colors", HEALTH_TILE[health])} aria-hidden>
                        <Server size={17} />
                    </div>
                    <div className="flex min-w-0 flex-[1_1_10rem] flex-wrap items-center gap-x-1.5 gap-y-1">
                        {/* 名稱 = 通道頁面的連結（Ctrl / ⌘ 點開新分頁）。/ The name links to the tunnel's page. */}
                        <h3 className="flex min-w-0 items-center text-[1.125rem] leading-tight text-foreground" title={tunnel.host_friendly_name}>
                            <Link href={href} prefetch={false} className="min-w-0 truncate rounded-sm underline-offset-4 group-hover/open:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60">
                                {tunnel.host_friendly_name}
                            </Link>
                            <ChevronRight size={16} className="shrink-0 text-muted-foreground/60 transition-colors group-hover/open:text-foreground" aria-hidden />
                        </h3>
                        {tunnel.pinned && <PinButton pinned onToggle={actions.onTogglePin ? () => actions.onTogglePin!(tunnel.id, false) : undefined} />}
                        <HostKeyAlert changed={tunnel.host_key_changed} claimed={tunnel.device_claimed} onOpen={() => actions.onDetails(tunnel.id, "identity")} />
                        <TunnelRowNotes tunnel={tunnel} health={health} onOpen={(tab) => actions.onDetails(tunnel.id, tab)} />
                    </div>
                    <TunnelStatusPill health={health} lastSeenAt={tunnel.last_seen_at} leftAt={tunnel.left_at} className="ml-auto shrink-0" />
                </div>
                {/* 離線時的最後上線，接外網 + 內網 IP（點一下複製）；兩樣都沒有就沒有這一行。「最後上線」不放在名稱那一行的狀態下面：
                    它比狀態寬得多，窄卡片上會連狀態一起被擠到名稱下面靠右。/ Last seen when offline, then the public + LAN IP
                    (a click copies); no line when there is neither. "Last seen" does not sit under the status on the name's
                    row: it is far wider, and on a narrow card it dragged the status below the name, right-aligned. */}
                {(tunnel.endpoint || health === "offline") && (
                    <div className={LINE}>
                        {health === "offline" && <TunnelLastSeen at={tunnel.last_seen_at} leftAt={tunnel.left_at} />}
                        <TunnelEndpointChip variant="text" endpoint={tunnel.endpoint} />
                        <TunnelLanChip variant="text" endpoint={tunnel.endpoint} />
                    </div>
                )}
                {/* 我的關係 + 分享 + 誰在用 / My relation + sharing + who is using it */}
                <div className={LINE}>
                    <TunnelAccessBadges variant="text" tunnel={tunnel} sharedCount={sharedCount} onRequests={() => actions.onShare(tunnel.id)} onShare={() => actions.onShare(tunnel.id)} />
                    <TunnelPresenceButton variant="text" presence={tunnel.presence} tunnelId={tunnel.id} />
                </div>
            </div>

            {/* 右上角的「更多」：在可點的上半裡，但它是按鈕，不會換頁。/ "More" in the top right: inside the clickable part, but a button never navigates. */}
            <TunnelActions tunnel={tunnel} variant="icon" className="absolute top-4.5 right-2.5" {...actions} />

            {/* 下半：開啟按鈕，點空白處也不換頁。/ Lower part: the open buttons; a click on the gaps never navigates. */}
            <div data-row-ignore className="cursor-auto border-t border-border/70 p-4 pt-3">
                <TunnelOpenButtons tunnel={tunnel} online={isActive} degraded={health === "degraded"} />
            </div>
        </article>
    );
}
