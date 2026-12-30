"use client";

/**
 * 一個人的存取從現在起怎麼變，一條直的時間軸：一站一行（什麼時候、哪個權限、哪些帳號、經由誰），上下對齊；左邊的線越深權限越高，跟上一站一樣的字比較淡，
 * 一眼看得出變的是什麼。有哪些站是 `stopsOf`（`lib/moments.ts`）算的。
 * How someone's access changes from now on, as an upright timeline: a stop a line (when, which permission, which accounts, through whom), in columns. The darker the rail on
 * the left, the higher the permission, and what is the same as at the stop before is lighter, so what changes shows at a glance. Which stops there are is `stopsOf`'s to say.
 */
import React, { useState } from "react";
import { Users } from "lucide-react";
import { momentText } from "@/lib/fallback";
import { useI18n } from "@/lib/i18n";
import type { Stop } from "@/lib/moments";
import { foldList } from "@/lib/peopleGroups";
import { LEVEL_LABEL } from "@/lib/shareLevels";
import { cn } from "@/lib/utils";
import type { SharePermission } from "@/types/accessRequest";

const RAIL: Record<SharePermission, string> = { admin: "w-0.5 bg-foreground", edit: "w-0.5 bg-foreground/40", view: "w-0.5 bg-foreground/15" };
/** 中間有一段什麼都沒有。/ A while with nothing in between. */
const GAP = "border-l border-dashed border-muted-foreground/60";

/** 帳號一個一個排，換行不會切在 `www-data` 中間；一整行還放不下的才切。/ Account by account, so a line never breaks inside `www-data`; only a name longer than a line does. */
function Names({ all }: { all: string[] }) {
    return all.map((name, i) => (
        <React.Fragment key={name}>
            {i > 0 && " "}
            <span className="inline-block max-w-full">{i < all.length - 1 ? `${name},` : name}</span>
        </React.Fragment>
    ));
}

export function AccessTimeline({ name, stops, className }: { name: string; stops: Stop[]; className?: string }) {
    const { t, locale } = useI18n();
    const [open, setOpen] = useState(false);
    // 六站以內都列；更多的先列五站。/ Up to six stops are all there; of more, the first five.
    const { shown, more } = foldList(stops, stops.length > 6 ? 5 : 6);
    const listed = open ? stops : shown;
    const tone = (news: boolean) => (news ? "text-foreground" : "text-muted-foreground");
    return (
        <div className={cn("@container", className)}>
            <ol
                aria-label={t("share.ahead.label", { name })}
                className="grid text-xs leading-relaxed @md:grid-cols-[auto_auto_minmax(0,max-content)_minmax(0,max-content)] @md:justify-start @md:gap-x-4"
            >
                {listed.map(({ from, held, group, news }, i) => (
                    <li key={from ?? "now"} className="relative pb-2 pl-5 last:pb-0 @md:col-span-full @md:grid @md:grid-cols-subgrid @md:pb-1">
                        {i < stops.length - 1 && (
                            <span aria-hidden className={cn("absolute top-[0.9rem] bottom-[-0.3rem] left-[2.5px]", held.permission ? RAIL[held.permission] : GAP)} />
                        )}
                        <span
                            aria-hidden
                            className={cn("absolute top-[0.42rem] left-0 size-[7px] rounded-full", from === null ? "bg-foreground" : cn("ring-1 ring-inset", held.permission ? "ring-foreground/60" : "ring-muted-foreground/40"))}
                        />
                        <span className="block text-muted-foreground first-letter:uppercase @md:whitespace-nowrap">{from === null ? t("share.ahead.now") : momentText(from, locale)}</span>
                        {held.permission === null ? (
                            <span className={cn("block first-letter:uppercase @md:col-span-3", tone(news.permission))}>{t("share.access.none")}</span>
                        ) : (
                            <span className="flex flex-wrap gap-x-2.5 @md:contents">
                                <span className={tone(news.permission)}>{t(LEVEL_LABEL[held.permission])}</span>
                                {/* 沒有說經由誰的話，那一欄的位置也給帳號。/ Where no group is said, the accounts have its column as well. */}
                                <span className={cn("min-w-0 [overflow-wrap:anywhere]", held.accounts.length > 0 && "font-mono", group === null && "@md:col-span-2", tone(news.accounts))}>
                                    {held.everyAccount ? t("share.ahead.every") : held.accounts.length === 0 ? t("share.ahead.noLogin") : <Names all={held.accounts} />}
                                </span>
                                {group !== null && (
                                    <span className={cn("flex min-w-0 items-start gap-1", tone(news.group))}>
                                        <Users size={12} className="mt-[0.3rem] shrink-0" aria-hidden />
                                        <span className="min-w-0 [overflow-wrap:anywhere]">{t("share.group.via", { name: group })}</span>
                                    </span>
                                )}
                            </span>
                        )}
                    </li>
                ))}
                {more > 0 && (
                    <li className="pl-5 @md:col-span-full">
                        <button type="button" onClick={() => setOpen((v) => !v)} aria-expanded={open} className="text-muted-foreground underline underline-offset-2 hover:text-foreground">
                            {open ? t("peopleGroups.showLess") : t("share.ahead.more", { count: more })}
                        </button>
                    </li>
                )}
            </ol>
        </div>
    );
}
