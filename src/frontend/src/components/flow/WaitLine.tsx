"use client";

/**
 * 還在等的那一行：在做什麼、過了多久；等久了多一句為什麼會久、可以怎麼辦。很快就好的什麼都不顯示（`lib/waitLine.ts`）。
 * 給沒有步驟可以列的等待用；有步驟的用 `StepRail` / `ProgressSteps`。
 * The line about something still running: what it is and for how long; once it takes long, also why it can and what to
 * do. Something quick shows nothing (`lib/waitLine.ts`). For a wait that has no steps to list; one that has them uses
 * `StepRail` / `ProgressSteps`.
 */
import type { ReactNode } from "react";
import { Loader2 } from "lucide-react";
import { useNow } from "@/hooks/useNow";
import { cn } from "@/lib/utils";
import { waitStage } from "@/lib/waitLine";
import { Elapsed } from "./ProgressSteps";

export function WaitLine({ since, hint, className, children }: { since: number; hint?: ReactNode; className?: string; children: ReactNode }) {
    const stage = waitStage(since, useNow(500));
    if (stage === "none") return null;
    return (
        <div className={cn("flex items-start gap-2 text-xs text-muted-foreground", className)}>
            <Loader2 size={14} className="mt-0.5 shrink-0 animate-spin text-primary" aria-hidden />
            <div className="min-w-0 flex-1">
                <p className="flex flex-wrap items-baseline gap-x-2">
                    <span role="status" className="min-w-0 break-words text-foreground">{children}</span>
                    <Elapsed since={since} />
                </p>
                {hint && stage === "hint" && <p className="mt-0.5 leading-relaxed">{hint}</p>}
            </div>
        </div>
    );
}
