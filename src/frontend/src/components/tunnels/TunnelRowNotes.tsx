/**
 * 列表列 / 卡片上的「幾項待處理」記號：一個圖示加一個數字。裝置警告、多出來或舊名稱的服務、不合規則的通道名稱以前各是
 * 一個警示色的字（一列最多三個），而正式環境上幾乎每台裝置都有一兩個，整頁都是黃字，真正要看的反而看不見。現在收成一個
 * 記號：滑過（或聚焦）列出是哪幾件，點了到通道頁面處理——都在同一個分頁就去那個分頁，不然去總覽。只有舊名稱這類不急的
 * 是淡色的 ⓘ，有警告才是警示色的 ⚠。算哪些、去哪裡在 `lib/tunnelPage.ts`（`rowNotes`，跟通道頁面的「需要處理」同一個來源）。
 * The "N to check" marker of a list row / card: one icon and a number. Device warnings, an extra or older-named
 * service and a tunnel name ssh can't use each used to be a warning-coloured phrase (up to three a row), and nearly
 * every real device has one or two, so the page was yellow all over. Now they are one marker: hover (or focus) lists
 * them, a click opens the tunnel's page where they are dealt with — their tab when they share one, else the overview.
 * Notes that can wait (an older name) are a faint ⓘ; a warning makes it a warning-coloured ⚠. What counts and where
 * it leads is `rowNotes` in `lib/tunnelPage.ts`, the same source as the tunnel page's "needs attention".
 */
import React from "react";
import { Info, TriangleAlert } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { rowNotes, rowNotesTarget, type AttentionTunnel, type TunnelTab } from "@/lib/tunnelPage";
import { quiet } from "@/components/tunnels/quiet";
import type { TunnelHealth } from "@/types/tunnel";

export function TunnelRowNotes({ tunnel, health, onOpen }: { tunnel: AttentionTunnel; health: TunnelHealth; onOpen: (tab: TunnelTab) => void }) {
    const { t } = useI18n();
    const notes = rowNotes(tunnel, health);
    if (notes.length === 0) return null;
    const warning = notes.some((n) => n.tone === "warning");
    const label = t("tunnels.notes", { count: notes.length });
    const what = notes.map((n) => t(n.key));
    const Icon = warning ? TriangleAlert : Info;
    return (
        <button
            type="button"
            onClick={() => onOpen(rowNotesTarget(notes))}
            // 是哪幾件也放進名稱：只放在 title 的話，螢幕報讀與鍵盤只聽得到一個數字。/ The items are in the name too: in the title alone, a screen reader or the keyboard would get a bare number.
            aria-label={`${label} — ${what.join(" · ")}`}
            title={[label, ...what.map((w) => `· ${w}`), t("tunnels.notesHint")].join("\n")}
            className={quiet(warning ? "warning" : "muted", "shrink-0 tabular-nums")}
        >
            <Icon aria-hidden /> {notes.length}
        </button>
    );
}
