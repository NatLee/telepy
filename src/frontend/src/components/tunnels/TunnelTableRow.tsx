/**
 * 通道表格列（清單檢視）：一條通道一行，只放找通道、開通道、看誰能用所需要的——名稱（旁邊是已釘選的圖釘、紅色的主機金鑰
 * 警示與「幾項待處理」記號）、狀態（離線時接最後上線）、外網與內網 IP、我的關係 + 分享 + 誰在用、開啟按鈕與「更多」選單。
 * 埠、作業系統、連線方式、延遲、說明、標籤都在通道頁面（整列點了就進去，按鈕那一欄除外），搜尋照樣找得到。
 * 誰先折行：表格夠寬（容器 ≥ 68rem）時 IP 固定一行，放不下的由存取那一格自己折（只有東西多的那一列變高）；IP 一折，
 * 每一列都會變兩行。更窄時 IP 也能折，不截斷、也不橫向捲動。
 * Tunnel table row (list view): one line per tunnel, holding only what finding a tunnel, opening it and seeing who may
 * use it take — the name (with the pin once pinned, the red host-key alert and the "N to check" marker), the status
 * (last seen after it when offline), the public and LAN IP, my relation + sharing + who is using it, the open buttons
 * and the "More" menu. Port, OS, way in, latency, description and labels live on the tunnel's page (a click anywhere
 * on the row but the buttons column opens it), and search still finds them. What wraps first: from a wide enough
 * table (container ≥ 68rem) the IP stays on one line and the access cell wraps by itself (only the busy row grows);
 * a wrapped IP makes every row two lines. Narrower, the IP may wrap too; nothing is cut off or scrolls sideways.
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
import { PinButton } from "@/components/tunnels/TunnelTags";
import { TunnelEndpointChip, TunnelLanChip } from "@/components/tunnels/TunnelEndpoint";
import { HostKeyAlert } from "@/components/tunnels/HostKeyAlert";
import { TunnelRowNotes } from "@/components/tunnels/TunnelRowNotes";
import { TunnelPresenceButton } from "@/components/tunnels/TunnelPresence";
import { useRowLink } from "@/hooks/useRowLink";
import { cn } from "@/lib/utils";

interface TunnelTableRowProps extends TunnelActionHandlers {
    tunnel: Tunnel;
    isActive: boolean;
    sharedCount: number;
}

/** 一格的內容：一行，放不下就折行（每一項自己不折）。/ A cell's content: one line, wrapping between items when they don't fit. */
const CELL = "flex flex-wrap items-center gap-x-2.5 leading-5";

export function TunnelTableRow({ tunnel, isActive, sharedCount, ...actions }: TunnelTableRowProps) {
    const health = liveHealth(tunnel, isActive);
    const href = tunnelPageUrl(tunnel.id);
    const open = useRowLink(href);
    return (
        <tr data-refresh-item {...open} className="group cursor-pointer transition-colors hover:bg-surface">
            {/* 名稱 + 已釘選 + 要注意的事 / Name + pinned + what needs attention */}
            <td className="px-3 py-1.5 align-middle">
                <div className="flex min-w-0 items-center gap-2.5">
                    <div className={cn("grid size-7 shrink-0 place-items-center rounded-md border", HEALTH_TILE[health])} aria-hidden>
                        <Server size={14} />
                    </div>
                    <p className="flex min-w-0 max-w-[18rem] items-center text-sm text-foreground" title={tunnel.host_friendly_name}>
                        <Link href={href} prefetch={false} className="min-w-0 truncate rounded-sm underline-offset-4 group-hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60">
                            {tunnel.host_friendly_name}
                        </Link>
                        <ChevronRight size={14} className="shrink-0 text-muted-foreground/0 transition-colors group-hover:text-foreground" aria-hidden />
                    </p>
                    {tunnel.pinned && <PinButton pinned onToggle={actions.onTogglePin ? () => actions.onTogglePin!(tunnel.id, false) : undefined} className="-ml-1.5" />}
                    <HostKeyAlert changed={tunnel.host_key_changed} claimed={tunnel.device_claimed} onOpen={() => actions.onDetails(tunnel.id, "identity")} />
                    <TunnelRowNotes tunnel={tunnel} health={health} onOpen={(tab) => actions.onDetails(tunnel.id, tab)} />
                </div>
            </td>
            {/* 狀態（離線時接最後上線）/ Status (last seen after it when offline) */}
            <td className="px-3 py-1.5 align-middle">
                <div className={cn(CELL, "gap-x-2")}>
                    <TunnelStatusPill health={health} lastSeenAt={tunnel.last_seen_at} leftAt={tunnel.left_at} />
                    {health === "offline" && <TunnelLastSeen at={tunnel.last_seen_at} leftAt={tunnel.left_at} />}
                </div>
            </td>
            {/* 外網 + 內網 IP（點一下複製）/ Public + LAN IP (a click copies) */}
            <td className="px-3 py-1.5 align-middle">
                <div className={cn(CELL, "@[68rem]:flex-nowrap")}>
                    <TunnelEndpointChip variant="text" endpoint={tunnel.endpoint} />
                    <TunnelLanChip variant="text" endpoint={tunnel.endpoint} />
                </div>
            </td>
            {/* 我的關係 + 分享 + 誰在用 / My relation + sharing + who is using it */}
            <td className="px-3 py-1.5 align-middle">
                <div className={CELL}>
                    <TunnelAccessBadges variant="text" tunnel={tunnel} sharedCount={sharedCount} onRequests={() => actions.onShare(tunnel.id)} onShare={() => actions.onShare(tunnel.id)} />
                    <TunnelPresenceButton variant="text" presence={tunnel.presence} tunnelId={tunnel.id} />
                </div>
            </td>
            {/* 按鈕欄：點空白處也不換頁。/ The buttons column: a click on its gaps never navigates. */}
            <td data-row-ignore className="cursor-auto px-3 py-1.5 align-middle whitespace-nowrap text-right">
                <div className="flex items-center justify-end gap-1.5">
                    <TunnelOpenButtons tunnel={tunnel} online={isActive} degraded={health === "degraded"} variant="compact" />
                    <TunnelActions tunnel={tunnel} variant="icon" {...actions} />
                </div>
            </td>
        </tr>
    );
}
