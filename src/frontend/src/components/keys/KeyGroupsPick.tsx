"use client";

/**
 * 選一把金鑰要在哪些金鑰群組（一把可以在好幾組）：每組一格可勾選的方塊，群組多時上面有搜尋。新增金鑰與金鑰詳細資訊共用。
 * Pick the key groups a key is in (several allowed): one tickable tile per group, with a search when there are many.
 * Shared by the add dialog and key details.
 */
import React, { useState } from "react";
import { Check, Layers, Search } from "lucide-react";
import { Input } from "@/components/ui/input";
import { useI18n } from "@/lib/i18n";
import { groupMatches } from "@/lib/groups";
import { cn } from "@/lib/utils";
import type { KeyGroup } from "@/types/groups";

/** 群組超過幾個才出現搜尋。/ How many groups before a search appears. */
const SEARCH_FROM = 9;

export function KeyGroupsPick({ id, groups, picked, onChange }: { id?: string; groups: KeyGroup[]; picked: number[]; onChange: (next: number[]) => void }) {
    const { t } = useI18n();
    const [query, setQuery] = useState("");
    // 搜尋框只在群組多時出現；群組變少、框不見了，打過的字就不再篩（不然有的群組藏起來又清不掉）。
    // The search shows only with many groups; once the box is gone its text no longer filters (else groups stayed hidden).
    const terms = groups.length >= SEARCH_FROM ? query.trim().toLowerCase().split(/\s+/).filter(Boolean) : [];
    // 搜尋不會把已勾的藏起來。/ Searching never hides a ticked group.
    const shown = groups.filter((g) => picked.includes(g.id) || terms.length === 0 || groupMatches(g, terms));
    const toggle = (gid: number) => onChange(picked.includes(gid) ? picked.filter((x) => x !== gid) : [...picked, gid]);
    return (
        <div className="space-y-2" id={id}>
            {groups.length >= SEARCH_FROM && (
                <div className="relative max-w-xs">
                    <Search size={14} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" aria-hidden />
                    <Input type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("groups.key.pickSearch")} aria-label={t("groups.key.pickSearch")} className="h-8 pl-8" />
                </div>
            )}
            <div role="group" aria-label={t("groups.key.field")} className="flex flex-wrap gap-1.5">
                {shown.map((g) => {
                    const on = picked.includes(g.id);
                    return (
                        <button
                            key={g.id}
                            type="button"
                            role="checkbox"
                            aria-checked={on}
                            onClick={() => toggle(g.id)}
                            className={cn(
                                "inline-flex max-w-full items-center gap-1.5 rounded-md border px-2 py-1 text-sm transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60",
                                on ? "border-primary/40 bg-primary/8 text-foreground" : "border-border bg-card text-foreground/80 hover:border-foreground/25"
                            )}
                        >
                            <span className={cn("grid size-4 shrink-0 place-items-center rounded-sm border", on ? "border-primary bg-primary text-primary-foreground" : "border-input")} aria-hidden>
                                {on && <Check size={11} />}
                            </span>
                            <Layers size={13} className="shrink-0 text-muted-foreground" aria-hidden />
                            <span className="min-w-0 [overflow-wrap:anywhere]">{g.name}</span>
                        </button>
                    );
                })}
            </div>
            {shown.length === 0 && <p className="text-xs text-muted-foreground">{t("groups.key.pickNone")}</p>}
        </div>
    );
}
