"use client";

/**
 * 範例要填的「你的東西」（`CliContext`），CLI 頁與指令速查共用一份：伺服器網址、選中的通道與帳號、另一條通道、
 * 一個標籤、一個自己的通道群組、那條通道最常用的工具箱片段。帳號由頁面決定（CLI 頁 = 預設以外的那個，速查 = 你選的），
 * 其他的在這裡挑。以前兩頁各填各的：速查只填通道和帳號，標籤、群組、片段一直留著 `<…>`。
 * What the examples are filled with (`CliContext`), one hook for the CLI page and the command sheet: the server URL,
 * the selected tunnel and account, a second tunnel, a label, one of the person's tunnel groups and the tunnel's most
 * used snippet. The page decides the account (CLI page = one other than the default, sheet = the one picked); the rest
 * is picked here. The two pages used to fill in on their own, and the sheet left labels, groups and snippets as `<…>`.
 */
import { useEffect, useMemo, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { useMcpServerUrl } from "@/hooks/useMcpPage";
import { useTunnelGroups } from "@/hooks/useTunnelGroups";
import type { CliContext } from "@/lib/cliGuide";
import type { Snippet, SnippetList } from "@/lib/snippets";
import type { Tunnel } from "@/types/tunnel";

/** 最常用、再來最近用的片段。/ The most used snippet, then the most recently used. */
function favouriteSnippet(list: Snippet[]): Snippet | null {
    return [...list].sort((a, b) => b.use_count - a.use_count || (b.last_used_at ?? "").localeCompare(a.last_used_at ?? ""))[0] ?? null;
}

/** 標籤：先挑 `k=v` 形式、又有好幾條通道共用的（`--label` 才有意思）。/ Prefer a `k=v` label shared by several tunnels. */
function pickLabel(tunnels: Tunnel[], selected: Tunnel | null): string | null {
    const count = new Map<string, number>();
    for (const t of tunnels) for (const l of t.labels ?? []) count.set(l, (count.get(l) ?? 0) + 1);
    const score = (l: string) => (l.includes("=") ? 2 : 0) + ((count.get(l) ?? 0) > 1 ? 1 : 0) + ((selected?.labels ?? []).includes(l) ? 0.5 : 0);
    return [...count.keys()].sort((a, b) => score(b) - score(a) || a.localeCompare(b))[0] ?? null;
}

/** `tunnels` 照頁面的順序（「另一條通道」取第一條不是選中的）。/ `tunnels` in the page's order (the second tunnel is the first other one). */
export function useCliContext(tunnels: Tunnel[], selected: Tunnel | null, account: string | null): CliContext {
    // 伺服器網址 = RFC 9728 的 resource（反映 PUBLIC_URL）去掉 /mcp。/ The server URL = the RFC 9728 resource minus /mcp.
    const mcpUrl = useMcpServerUrl();
    const base = mcpUrl ? mcpUrl.replace(/\/mcp\/?$/, "") : "";
    const { groups } = useTunnelGroups();

    const [snippet, setSnippet] = useState<{ tunnelId: number; snippet: Snippet | null } | null>(null);
    const selectedId = selected?.id ?? null;
    useEffect(() => {
        if (selectedId === null) return;
        let cancelled = false;
        (async () => {
            const res = await apiFetch(`/api/snippets?tunnel_id=${selectedId}`).catch(() => null);
            const list = res?.ok ? await readJson<SnippetList>(res) : null;
            if (!cancelled) setSnippet({ tunnelId: selectedId, snippet: favouriteSnippet(list?.snippets ?? []) });
        })();
        return () => {
            cancelled = true;
        };
    }, [selectedId]);
    // 換了通道、新的還沒回來時不拿上一條的片段。/ Never the previous tunnel's snippet while the new one loads.
    const current = snippet && snippet.tunnelId === selectedId ? snippet.snippet : null;

    return useMemo(() => {
        const group = groups.find((g) => selected && g.tunnel_ids.includes(selected.id)) ?? groups.find((g) => g.tunnel_ids.length > 0) ?? null;
        const other = tunnels.find((t) => t.id !== selected?.id) ?? null;
        return {
            base,
            tunnel: selected?.host_friendly_name ?? null,
            account,
            other: other?.host_friendly_name ?? null,
            label: pickLabel(tunnels, selected),
            group: group?.name ?? null,
            snippet: current ? { name: current.name, vars: current.variables.filter((v) => !v.default).map((v) => v.name) } : null,
        };
    }, [base, selected, account, tunnels, groups, current]);
}
