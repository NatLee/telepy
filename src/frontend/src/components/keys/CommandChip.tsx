/**
 * 說明文字裡的一行指令：等寬字 + 複製鈕，放在句子旁邊，太長就自己換行（不截斷）。
 * One command inside help text: monospace plus a copy button, beside a sentence; it wraps rather than being cut.
 */
import React from "react";
import { CopyButton } from "@/components/ui/CopyButton";

export function CommandChip({ command }: { command: string }) {
    return (
        <span className="inline-flex max-w-full items-center rounded-md bg-surface py-px pl-2 pr-0.5 align-middle ring-1 ring-inset ring-border">
            <code className="min-w-0 font-mono text-xs text-foreground [overflow-wrap:anywhere]">{command}</code>
            <CopyButton value={command} className="size-6 rounded-md [&_svg]:size-3.5" />
        </span>
    );
}
