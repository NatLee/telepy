"use client";

/**
 * 一句話旁邊站著 Tapi 的小提示，給「這一塊現在是空的」的時刻用：
 *
 * - `NoMatch`：搜尋或篩選後一個都不剩。
 * - `LoadFailed`：這一塊的資料沒載進來（整塊空掉時用；蓋在舊資料上方的橫幅仍然是 Callout）。
 *
 * Tapi 跟文字在同一行、大小跟著字級（em），所以原本那一行的高度幾乎不變；`className` 照原本的 <p> 給
 * （`py-8 text-center`）。`as` 換標籤（清單裡用 `li`）。
 *
 * A line of text with Tapi standing next to it, for the moments when a block is empty:
 *
 * - `NoMatch`: nothing is left after a search or filter.
 * - `LoadFailed`: this block's data did not arrive (use it when the block is empty; a banner above
 *   stale data stays a Callout).
 *
 * Tapi sits on the text's line and follows its font size (em), so the line is about as tall as it
 * was; `className` is what the plain <p> had (`py-8 text-center`). `as` changes the tag (`li` in a list).
 */
import * as React from "react";
import { cn } from "@/lib/utils";
import { Tapi } from "@/components/brand/Tapi";
import type { MascotPose } from "@/lib/mascot";

interface TapiNoteProps {
    children: React.ReactNode;
    className?: string;
    as?: "p" | "li" | "div" | "span";
}

function TapiNote({ pose, size, children, className, as: Tag = "p", role }: TapiNoteProps & { pose: MascotPose; size: string; role?: string }) {
    return (
        <Tag data-slot="tapi-note" role={role} className={className}>
            <Tapi pose={pose} size={size} className="mr-[0.55em] inline-block align-[-0.4em]" />
            {children}
        </Tag>
    );
}

export function NoMatch({ className, ...props }: TapiNoteProps) {
    return <TapiNote pose="idle" size="1.8em" className={cn("text-sm text-muted-foreground", className)} {...props} />;
}

export function LoadFailed({ className, ...props }: TapiNoteProps) {
    return <TapiNote pose="surprised" size="1.8em" role="alert" className={cn("text-sm text-destructive", className)} {...props} />;
}
