"use client";

/**
 * 還在等的那一行：在做什麼、過了多久；等久了多一句為什麼會久、可以怎麼辦。很快就好的什麼都不顯示（`lib/waitLine.ts`）。
 * 給沒有步驟可以列的等待用；有步驟的用 `StepRail` / `ProgressSteps`。伺服器會說做到哪的用 `ServerWait`，裡面就是這一行。
 * The line about something still running: what it is and for how long; once it takes long, also why it can and what to
 * do. Something quick shows nothing (`lib/waitLine.ts`). For a wait that has no steps to list; one that has them uses
 * `StepRail` / `ProgressSteps`. Work the server tells about uses `ServerWait`, which is this line inside.
 */
import { useEffect, useState, type ReactNode } from "react";
import { Loader2 } from "lucide-react";
import { LineHold } from "@/components/ui/page-hold";
import { useNow } from "@/hooks/useNow";
import { cn } from "@/lib/utils";
import { waitStage } from "@/lib/waitLine";
import { FoldAway } from "./FoldAway";
import { Elapsed } from "./ProgressSteps";

export function WaitLine({ since, numbers = [], done = null, hint, note, atOnce = false, silent = false, className, children }: {
    since: number;
    /** 第幾個共幾個、傳了多少。/ Which one of how many, how much of it was sent. */
    numbers?: readonly string[];
    /** 做了多少，0 到 1：畫成一條。/ How much is done, 0 to 1: drawn as a bar. */
    done?: number | null;
    hint?: ReactNode;
    /** 現在就要說的；有它就不說 `hint`。之後可能會有、現在還沒有的給 `null`，來的時候才會展開。/ Said right away, in place of the `hint`. `null` when it may come later: it unfolds then. */
    note?: ReactNode;
    /** 什麼時候出現由外面決定。/ The caller decides when it appears. */
    atOnce?: boolean;
    /** 螢幕閱讀器從別的地方聽得到（這一頁的第二份、`ServerWait` 在外面唸）：這裡不再說一次。/ A screen reader gets it from elsewhere (a second copy on this page; `ServerWait` says it from outside), so not again here. */
    silent?: boolean;
    className?: string;
    children: ReactNode;
}) {
    const stage = waitStage(since, useNow(500));
    if (stage === "none" && !atOnce) return null;
    const more = note ?? (stage === "hint" ? hint : null);
    return (
        <div className={cn("flex items-start gap-2 text-xs text-muted-foreground", className)}>
            <Loader2 size={14} className="mt-0.5 shrink-0 animate-spin text-primary" aria-hidden />
            <div className="relative min-w-0 flex-1">
                <LineHold>
                    <p className="flex flex-wrap items-baseline gap-x-2">
                        {!silent && <Aloud>{children}</Aloud>}
                        <span aria-hidden className="min-w-0 break-words text-foreground">{children}</span>
                        {numbers.map((said, i) => <span key={i} className="tabular-nums">{said}</span>)}
                        {stage !== "none" && <Elapsed since={since} />}
                    </p>
                </LineHold>
                <FoldAway open={done !== null} clip>
                    <span className="mt-1.5 mb-1 block h-1 overflow-hidden rounded-full bg-muted" aria-hidden>
                        <Bar done={done} />
                    </span>
                </FoldAway>
                {/* 收著的那一段唸不到，所以要唸的放在一直都在的這裡。/ What is folded away can't be read out, so what should be is here, where it always is. */}
                {!silent && <Aloud>{note}</Aloud>}
                {(hint !== undefined || note !== undefined) && (
                    <FoldAway open={!!more} clip>
                        <p aria-hidden={note ? true : undefined} className="pt-0.5 leading-relaxed">{more}</p>
                    </FoldAway>
                )}
            </div>
        </div>
    );
}

/**
 * 做了多少的那一段。換到下一步、從頭算起時是新的一段，不會倒著縮回去；`null`（正在收起來）時留著最後的樣子。
 * How much is done. A next step that counts from the beginning gets a new one, so it never runs backwards; `null` (it is folding away) leaves it as it was.
 */
function Bar({ done }: { done: number | null }) {
    const [bar, setBar] = useState({ done: done ?? 0, nth: 0 });
    if (done !== null && done !== bar.done) setBar({ done, nth: done < bar.done ? bar.nth + 1 : bar.nth });
    return <span key={bar.nth} className="block h-full rounded-full bg-primary transition-[width] duration-300 motion-reduce:transition-none" style={{ width: `${Math.round(bar.done * 100)}%` }} />;
}

/** 給螢幕閱讀器唸的。地方要先在，字晚一點才放進去：一起出現的字不一定會唸。/ What a screen reader says. The place comes first and the words a moment later: words that appear together with it may never be read out. */
export function Aloud({ children }: { children: ReactNode }) {
    const [there, setThere] = useState(false);
    useEffect(() => {
        const soon = setTimeout(() => setThere(true), 100);
        return () => clearTimeout(soon);
    }, []);
    return <span role="status" className="sr-only">{there && children}</span>;
}
