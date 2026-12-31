/**
 * 不再需要時平順收起，不是瞬間消失：上面的東西一下子不見，下面正在看的進度會整個往上跳。`children` 要自己帶下方間距（收起時
 * 一起收掉），外層就不要再用 space-y（非用不可時給 `className="my-0"`）。
 * Folds away when it is no longer needed instead of vanishing: when something above disappears at once, the progress being
 * watched below jumps. `children` bring their own space below (it folds with them), so the parent adds none (`my-0` in
 * `className` inside a `space-y`).
 */
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

/** 收起來要多久。/ How long folding takes. */
export const FOLD_MS = 500;

export function FoldAway({ open, clip = !open, className, children }: {
    open: boolean;
    /** 展開途中也裁掉超出去的部分；裡面有焦點外框或陰影就不要（預設只在收起時裁）。/ Cut off what sticks out while it unfolds too; not for content with focus rings or shadows (by default only while it folds away). */
    clip?: boolean;
    className?: string;
    children: ReactNode;
}) {
    return (
        <div
            inert={!open}
            className={cn(
                "grid transition-[grid-template-rows,opacity,visibility] duration-500 ease-in-out motion-reduce:transition-none",
                open ? "grid-rows-[1fr] opacity-100" : "invisible grid-rows-[0fr] opacity-0",
                className
            )}
        >
            <div className={cn("min-h-0 min-w-0", clip && "overflow-hidden")}>{children}</div>
        </div>
    );
}
