"use client";

/**
 * 「這段指令會加的裝置名稱」：複製指令之前，先列出它會寫進這台電腦的每個 `Host`，旁邊就是加前綴的按鈕。後端說「這個字
 * 在電腦上還有別的意思」的那幾個（`hosts[].also`）標成琥珀色、各說一句後果，而且不會被收在「還有 N 個」後面。ⓘ 打開
 * 一張小圖：ssh 先查自己的設定，所以寫進去的字就到裝置；加了前綴，兩邊都連得到。資料與挑哪些先列在 `lib/hostNames.ts`。
 * "Device names in this command": before a command is copied, every `Host` it writes on this computer is listed, with
 * the prefix one click away. The ones the backend says already mean something else there (`hosts[].also`) are amber,
 * each kind with one sentence on what follows, and never behind "N more". The ⓘ opens a small picture: ssh looks in
 * its own config first, so a word written there reaches the device; with a prefix both are reached. The data and the
 * choice of what to list first are in `lib/hostNames.ts`.
 */
import React, { useState } from "react";
import { Cpu, FileText, Info, Laptop, TriangleAlert } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Modal } from "@/components/ui/Modal";
import { FlowLink, FlowPath, FlowStop } from "@/components/flow/PathFlow";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { ALSO, firstNames, marked, type WrittenName } from "@/lib/hostNames";

/** 一列先列幾個（有話要說的不算在內，一定全列）。/ How many a row lists at first (marked ones always, on top of it). */
const ROW_LIMIT = 6;
/** 一句話裡最多點名幾個。/ How many names one sentence spells out. */
const SAID_LIMIT = 3;

const code = (s: string) => <code className="rounded bg-muted px-1 py-0.5 font-mono text-[0.85em] text-foreground [overflow-wrap:anywhere]">{s}</code>;

interface Props {
    names: WrittenName[];
    /** 我的前綴（空 = 沒有）。/ My prefix (empty = none). */
    prefix: string;
    /** 打開前綴的設定（沒有 = 這裡不能改）。/ Opens the prefix setting (absent = not changeable here). */
    onPrefix?: () => void;
    /** 多台：回到挑裝置的那一步看全部（那裡可以搜尋）。/ Several devices: back to the pick step, where all are listed and searchable. */
    onReview?: () => void;
    /** 說明圖裡的 Telepy 位址。/ Telepy's address in the picture. */
    serverHost?: string | null;
}

export function HostNames({ names, prefix, onPrefix, onReview, serverHost }: Props) {
    const { t, tn } = useI18n();
    const [info, setInfo] = useState(false);
    if (names.length === 0) return null;
    const { shown, rest } = onReview ? firstNames(names, ROW_LIMIT) : { shown: names, rest: 0 };
    const flagged = marked(names);
    // 說明圖用哪個名稱：有話要說的優先。/ The name the picture uses: a marked one first.
    const example = flagged[0] ?? names[0];

    return (
        <div className="space-y-2 rounded-lg bg-surface px-3 py-2.5 ring-1 ring-inset ring-border/70" data-host-names>
            {/* 名稱不多時標題與名稱同一行（一台裝置的對話框不必多佔一行）。/ With few names the title and the names share a line. */}
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
            <div className="flex items-center gap-1.5 text-sm text-foreground">
                {t("config.names.title")}
                <button type="button" onClick={() => setInfo(true)} className="grid size-6 place-items-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60" aria-label={t("config.names.info.open")} title={t("config.names.info.open")}>
                    <Info size={15} aria-hidden />
                </button>
            </div>
            <ul className="flex min-w-0 flex-1 basis-40 flex-wrap items-center gap-1.5" aria-label={t("config.names.title")}>
                {shown.map((n) => (
                    <li
                        key={n.alias}
                        className={cn(
                            "inline-flex min-h-7 max-w-full items-center gap-1.5 rounded-sm px-2 py-0.5 font-mono text-xs ring-1 ring-inset",
                            n.also ? "bg-warning/10 text-foreground ring-warning/40" : "text-foreground ring-border",
                        )}
                        title={n.username ? `ssh ${n.alias} (${n.username})` : `ssh ${n.alias}`}
                        data-also={n.also ?? undefined}
                    >
                        {n.also && <TriangleAlert size={12} className="shrink-0 text-warning" aria-hidden />}
                        <span className="min-w-0 [overflow-wrap:anywhere]">{n.alias}</span>
                    </li>
                ))}
                {rest > 0 && onReview && (
                    <li>
                        <button type="button" onClick={onReview} className="min-h-7 rounded-sm px-1.5 text-xs text-primary underline-offset-4 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60">
                            {t("config.names.review", { rest, count: names.length })}
                        </button>
                    </li>
                )}
            </ul>
            </div>
            {ALSO.map((kind) => {
                const of = flagged.filter((n) => n.also === kind);
                if (of.length === 0) return null;
                const said = of.slice(0, SAID_LIMIT);
                return (
                    <p key={kind} className="flex items-start gap-2 text-xs leading-relaxed text-foreground/85" data-also-line={kind}>
                        <TriangleAlert size={13} className="mt-0.5 shrink-0 text-warning" aria-hidden />
                        <span className="min-w-0">
                            {said.map((n, i) => (
                                <React.Fragment key={n.alias}>
                                    {i > 0 && t("config.names.comma")}
                                    {code(n.alias)}
                                </React.Fragment>
                            ))}
                            {of.length > said.length && t("config.names.andMore", { count: of.length - said.length })}
                            {t("config.names.colon")}
                            {t(`config.names.also.${kind}`)}
                        </span>
                    </p>
                );
            })}
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5">
                <p className="min-w-0 flex-1 basis-64 text-xs leading-relaxed text-muted-foreground">
                    {prefix ? tn(flagged.length > 0 ? "config.names.hintPrefixedMarked" : "config.names.hintPrefixed", { prefix: code(prefix) }) : t("config.names.hint")}
                </p>
                {onPrefix && (
                    <Button type="button" size="sm" variant="outline" onClick={onPrefix}>
                        {t(prefix ? "config.names.changePrefix" : "config.names.addPrefix")}
                    </Button>
                )}
            </div>
            <HostNamesInfoDialog isOpen={info} onClose={() => setInfo(false)} name={example} prefix={prefix} serverHost={serverHost} />
        </div>
    );
}

/**
 * 「一個裝置名稱在你電腦上做什麼」：路線圖（你打的字 → ssh 的設定 → Telepy → 裝置），下面一張對照表：沒有前綴時這個字
 * 到哪裡、加了前綴之後兩個字各到哪裡。用的是這段指令裡真的名稱與你現在的前綴（沒有就用 `work-` 示範）。
 * "What a device name does on your computer": a route map (the word you type → ssh's config → Telepy → the device),
 * then a table: where the word goes without a prefix, and where each of the two words goes with one. It uses a real
 * name of this command and your prefix (`work-` as the example when there is none).
 */
function HostNamesInfoDialog({ isOpen, onClose, name, prefix, serverHost }: { isOpen: boolean; onClose: () => void; name: WrittenName; prefix: string; serverHost?: string | null }) {
    const { t, tn } = useI18n();
    // 有前綴時，表格拿「沒有前綴的那個字」當對照。/ With a prefix, the table compares with the word without it.
    const bare = prefix && name.alias.startsWith(prefix) && name.alias.length > prefix.length ? name.alias.slice(prefix.length) : name.alias;
    const withPrefix = prefix ? name.alias : `work-${name.alias}`;
    const shownPrefix = prefix || "work-";
    const cell = "px-2.5 py-2 align-top sm:px-3";
    return (
        <Modal isOpen={isOpen} onClose={onClose} size="4xl" icon={<Info />} title={t("config.names.info.title")} description={t("config.names.info.description")}>
            <div className="space-y-5 text-sm">
                <figure aria-label={t("config.names.info.mapAria")}>
                    <FlowPath top>
                        <FlowStop icon={Laptop} title={<span className="font-mono text-[0.9em]">ssh {name.alias}</span>} sub={t("config.names.info.youType")} />
                        <FlowLink label={t("config.names.info.looksFirst")} state="ok" rail />
                        <FlowStop icon={FileText} title={<span className="font-mono text-[0.9em]">Host {name.alias}</span>} sub={t("config.names.info.inConfig")} />
                        <FlowLink label={t("config.names.info.through")} state="ok" rail />
                        <FlowStop brand title="Telepy" sub={serverHost || undefined} />
                        <FlowLink label={t("config.names.info.tunnel")} state="ok" rail />
                        <FlowStop icon={Cpu} title={t("config.block.device")} sub={name.username ? t("config.names.info.as", { user: name.username }) : undefined} />
                    </FlowPath>
                </figure>
                <p className="leading-relaxed text-muted-foreground">{t("config.names.info.body")}</p>
                {/* 三欄等寬、字會換行：手機上也不必橫向捲。/ Three equal columns whose text wraps: no sideways scroll on a phone. */}
                <div className="rounded-lg ring-1 ring-inset ring-border/70">
                    <table className="w-full table-fixed text-left text-sm [overflow-wrap:anywhere]">
                        <thead className="text-xs text-muted-foreground">
                            <tr className="border-b border-border/70">
                                <th scope="col" className={cn(cell, "font-normal")}>{t("config.names.info.colType")}</th>
                                <th scope="col" className={cn(cell, "font-normal")}>{t("config.names.info.colNoPrefix")}</th>
                                <th scope="col" className={cn(cell, "font-normal")}>{tn("config.names.info.colPrefix", { prefix: code(shownPrefix) })}</th>
                            </tr>
                        </thead>
                        <tbody className="divide-y divide-border/70">
                            <tr>
                                <th scope="row" className={cn(cell, "font-normal")}>{code(`ssh ${bare}`)}</th>
                                <td className={cell}>{t("config.names.info.toDevice")}</td>
                                <td className={cn(cell, "text-muted-foreground")}>{t("config.names.info.asBefore")}</td>
                            </tr>
                            <tr>
                                <th scope="row" className={cn(cell, "font-normal")}>{code(`ssh ${withPrefix}`)}</th>
                                <td className={cn(cell, "text-muted-foreground")}>{t("config.names.info.nothing")}</td>
                                <td className={cell}>{t("config.names.info.toDevice")}</td>
                            </tr>
                        </tbody>
                    </table>
                </div>
                <p className="text-xs leading-relaxed text-muted-foreground">{t("config.names.info.note")}</p>
            </div>
        </Modal>
    );
}
