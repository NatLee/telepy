"use client";

/**
 * 一把 token 的裝置代理連得到哪裡，兩個地方用同一套說法（`lib/apiTokens.proxyReach`，有測試）：
 *   清單那一列的提醒（`useProxyReachNote`）：有清單 = 安靜的「代理只到 …」；有 `proxy:use` 卻沒清單 = 警示色的
 *   「代理可連到任何地方」——以前這種什麼都不寫，看不出跟有限制的差在哪。
 *   資訊對話框裡的一段（`ProxyReachBlock`）：完整清單一項一項列出來（清單那一列只放得下一項或一個數字，手機沒有
 *   滑鼠提示）。
 * 已撤銷 / 過期的 token、或圖上那條路被切斷時不警告。token 建好就不能改，所以兩處都說「要限制 = 撤銷後重建」。個人 token 與通道 token 共用。
 * Where a token's device proxy reaches, said the same way in two places (`lib/apiTokens.proxyReach`, tested): the
 * list row's note (`useProxyReachNote`: a list = a quiet "Proxy only to …"; `proxy:use` without a list = a
 * warning-toned "Proxy reaches anywhere" — that case used to say nothing, so it read like a limited one), and a block
 * in the info dialog (`ProxyReachBlock`) that lists every destination (a row has room for one entry or a number, and
 * a phone has no tooltip). A token cannot be changed, so both say that limiting means revoking and making a new one.
 * Shared by personal and tunnel tokens.
 */
import React from "react";
import { TriangleAlert } from "lucide-react";
import { Chip } from "@/components/ui/section";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { proxyReach, unlistedScopes, type ApiToken } from "@/lib/apiTokens";
import type { CredentialItem } from "./CredentialList";

type Note = NonNullable<CredentialItem["notes"]>[number];

/** 清單那一列的提醒；警示只給還有效的 token。/ The list row's note; warnings only for a token that still works. */
export function useProxyReachNote() {
    const { t } = useI18n();
    return (tok: Pick<ApiToken, "scopes" | "proxy_destinations">, live: boolean): Note[] => {
        const reach = proxyReach(tok.scopes, tok.proxy_destinations);
        if (!reach) return [];
        if (reach.kind === "only")
            return [
                {
                    text: reach.list.length === 1 ? t("tokens.dest.noteOne", { dest: reach.list[0] }) : t("tokens.dest.noteMany", { count: reach.list.length }),
                    title: reach.list.join(", "),
                    tone: "muted",
                    // 一句話長：跟在狀態後面會折行，留下孤立的「·」。/ Sentence-long: inline it wraps and leaves a stray "·".
                    ownLine: true,
                    row: true,
                },
            ];
        if (!live) return [];
        return reach.kind === "any"
            ? [{ text: t("tokens.dest.noteAny"), title: t("tokens.dest.anyWhy"), tone: "warning", row: true }]
            : [{ text: t("tokens.dest.noteNone"), title: t("tokens.dest.noneWhy"), tone: "warning", row: true }];
    };
}

/** 資訊對話框裡的一段：標題 + 每一個目的地，或「哪裡都行」與原因。沒有 `proxy:use` 就不畫。
 *  The info dialog's block: a label and every destination, or "anywhere" with the reason. Nothing without `proxy:use`. */
/** `live` = 這把 token 還能用、圖上這條路也沒被切斷；不是的話只列清單，不再警告（沒有東西可撤銷了）。
 *  `live` = the token still works and the diagram's lane is not cut; otherwise only a list is shown, never a warning. */
export function ProxyReachBlock({ token, live, bare = false, className }: { token: Pick<ApiToken, "scopes" | "proxy_destinations">; live: boolean; /** 不畫標題（外面已經有了）。/ No label (the caller has one). */ bare?: boolean; className?: string }) {
    const { t, tn } = useI18n();
    const reach = proxyReach(token.scopes, token.proxy_destinations);
    // 詳細資訊（bare）一律照實寫；說明圖上失效的那條路不再警告。/ The details view (bare) always says it; a dead lane in the diagram does not warn.
    if (!reach || (!bare && !live && reach.kind !== "only")) return null;
    // 清單只管代理：瀏覽器與掃描不受它限制，跟建立對話框說的一樣。/ The list is the proxy's only: the browser and scans are not limited by it, as the create dialog says.
    const unlimited = live && reach.kind === "only" ? unlistedScopes(token.scopes) : [];
    return (
        <div className={cn("min-w-0 space-y-1", className)} data-testid="proxy-reach" data-reach={reach.kind}>
            <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                {!bare && <span className="text-xs text-muted-foreground">{t("tokens.dest.infoLabel")}</span>}
                {reach.kind === "only" ? (
                    reach.list.map((d) => (
                        <Chip key={d} mono className="max-w-full whitespace-normal [overflow-wrap:anywhere]">
                            {d}
                        </Chip>
                    ))
                ) : (
                    <Chip tone={live ? "warning" : "neutral"} className="max-w-full whitespace-normal">
                        {t(reach.kind === "any" ? "tokens.dest.any" : "tokens.dest.infoNone")}
                    </Chip>
                )}
            </div>
            {unlimited.length > 0 && (
                <p className="flex items-start gap-1.5 text-xs leading-relaxed text-warning" data-testid="proxy-reach-unlisted">
                    <TriangleAlert size={12} className="mt-0.5 shrink-0" aria-hidden />
                    <span>
                        {tn("tokens.dest.notBrowserTicked", {
                            list: (
                                <>
                                    {unlimited.map((s, i) => (
                                        <React.Fragment key={s}>
                                            {i > 0 ? " · " : null}
                                            <code className="font-mono text-[0.75rem]">{s}</code>
                                        </React.Fragment>
                                    ))}
                                </>
                            ),
                        })}
                    </span>
                </p>
            )}
            {live && reach.kind !== "only" && <p className="text-xs leading-relaxed text-muted-foreground">{t(reach.kind === "any" ? "tokens.dest.anyWhy" : "tokens.dest.noneWhy")}</p>}
        </div>
    );
}
