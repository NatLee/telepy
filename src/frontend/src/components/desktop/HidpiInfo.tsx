"use client";

/**
 * 「HiDPI 是什麼」：開關旁的 ⓘ 與它打開的說明。三段：
 *  1. 這台螢幕的數字（點數、真正的像素、關 / 開各會向遠端要多大；站台上限擋到時寫出來）。倍率是 1 的螢幕直接說「沒有差別」。
 *  2. 同一個字母在兩種像素格上的樣子：關 = 遠端一個像素蓋住螢幕 2×2 個像素，開 = 一個對一個。
 *  3. 打開之後看到什麼，取決於遠端會不會自己把介面放大：會（Windows 的 RDP）= 一樣大、更銳利；不會（xrdp、多數 VNC）= 全部剩一半大。
 *     （「關」的結果就是第 2 段寫的「大小和平常一樣」，不另外畫。）
 * 數字在 lib/hidpiInfo.ts（有測試），和連線時實際送出的是同一個算式。
 * "What HiDPI does": the ⓘ beside the switch and the explanation it opens. Three parts: this screen's numbers
 * (points, real pixels, what off / on ask the remote for, and the site's limit when it bites; a 1× screen is told
 * the switch changes nothing), one letter on the two pixel grids (off = one remote pixel over 2×2 screen pixels,
 * on = one for one), and what you see with it on, which depends on whether the remote enlarges its own interface
 * (Windows over RDP: same size, sharper; xrdp and most VNC: everything at half size).
 */
import React, { useState } from "react";
import { Info } from "lucide-react";
import { Callout } from "@/components/ui/callout";
import { Modal } from "@/components/ui/Modal";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { sizeLabel } from "@/lib/desktopDisplay";
import { factorText, hidpiFacts, sampleGlyph, type HidpiFacts } from "@/lib/hidpiInfo";

/** 示意圖用的格子：關 8×8、開 16×16，畫成一樣大。/ The sample grids, drawn at the same size. */
const COARSE = sampleGlyph(8);
const FINE = sampleGlyph(16);

/** 一個字母畫在 n×n 的格子上（細線 = 你螢幕的像素，墨 = 遠端的像素）。/ The letter on an n×n grid. */
function PixelGrid({ cells, label }: { cells: boolean[][]; label: string }) {
    const n = cells.length;
    const unit = 16 / n;
    return (
        <svg viewBox="0 0 16 16" className="aspect-square w-24 shrink-0 rounded-sm border border-border bg-background" role="img" aria-label={label}>
            {cells.flatMap((row, y) => row.map((on, x) => (on ? <rect key={`${x}-${y}`} x={x * unit} y={y * unit} width={unit} height={unit} className="fill-foreground" /> : null)))}
            {/* 你螢幕的像素格（16×16）。/ Your screen's pixel grid. */}
            {Array.from({ length: 15 }, (_, i) => (
                <React.Fragment key={i}>
                    <line x1={i + 1} y1={0} x2={i + 1} y2={16} strokeWidth={0.04} className="stroke-muted-foreground/40" />
                    <line x1={0} y1={i + 1} x2={16} y2={i + 1} strokeWidth={0.04} className="stroke-muted-foreground/40" />
                </React.Fragment>
            ))}
        </svg>
    );
}

/** 一張小桌面：一個視窗和幾行字，`scale` = 介面的大小（1 = 平常，0.5 = 剩一半）。/ A small desktop at an interface scale. */
function MiniDesktop({ scale, label }: { scale: number; label: string }) {
    const w = 60 * scale;
    const h = 40 * scale;
    const line = 4 * scale;
    return (
        <svg viewBox="0 0 96 60" className="w-24 shrink-0 rounded-sm border border-border bg-background" role="img" aria-label={label}>
            <rect x={6} y={6} width={w} height={h} strokeWidth={0.8} className="fill-card stroke-foreground" />
            <rect x={6} y={6} width={w} height={line * 1.6} className="fill-foreground" />
            {[0, 1, 2, 3].map((i) => (
                <rect key={i} x={6 + line} y={6 + line * (2.8 + i * 1.6)} width={w * (i === 3 ? 0.4 : 0.72)} height={line * 0.7} className="fill-foreground" />
            ))}
        </svg>
    );
}

function Fact({ label, value, warn }: { label: string; value: string; warn?: boolean }) {
    return (
        <div className="min-w-0">
            <dt className="text-xs text-muted-foreground">{label}</dt>
            <dd className={cn("font-mono text-sm tabular-nums", warn ? "text-warning" : "text-foreground")}>{value}</dd>
        </div>
    );
}

/** 圖在左、說明在右的一格。/ A picture with its caption to the right. */
function Shot({ picture, title, children }: { picture: React.ReactNode; title: string; children: React.ReactNode }) {
    return (
        <figure className="flex items-start gap-3">
            {picture}
            <figcaption className="min-w-0 text-xs text-pretty text-muted-foreground">
                <span className="block text-sm text-foreground">{title}</span>
                {children}
            </figcaption>
        </figure>
    );
}

interface DialogProps {
    isOpen: boolean;
    onClose: () => void;
    /** 站台的解析度上限（長邊）；不知道就不提。/ The site's limit on the longer side, when known. */
    max?: number | null;
}

export function HidpiInfoDialog({ isOpen, onClose, max = null }: DialogProps) {
    const { t } = useI18n();
    // 開著才量（螢幕可能換過）。/ Measured while open (the window may have moved to another screen).
    const facts: HidpiFacts | null = isOpen && typeof window !== "undefined" ? hidpiFacts({ width: window.screen.width, height: window.screen.height }, window.devicePixelRatio || 1, max) : null;
    // 示意圖一律用 2 倍的螢幕當例子（最常見）。/ The pictures always use a 2× screen as the example (the common case).
    const n = facts && facts.matters ? factorText(facts.factor) : "2";
    return (
        <Modal isOpen={isOpen} onClose={onClose} title={t("desktop.hidpi.title")} description={t("desktop.hidpi.lead")} icon={<Info />} size="2xl">
            <div className="space-y-5" data-hidpi-info={facts ? (facts.matters ? (facts.limited ? "limited" : "matters") : "same") : undefined}>
                {facts && !facts.matters && <Callout tone="info">{t("desktop.hidpi.same", { size: sizeLabel(facts.screen) })}</Callout>}
                {facts && facts.matters && (
                    <section className="space-y-2">
                        <h3 className="text-sm text-foreground">{t("desktop.hidpi.screen")}</h3>
                        <dl className="grid grid-cols-2 gap-x-4 gap-y-2 rounded-md bg-surface px-3 py-2 sm:grid-cols-4">
                            <Fact label={t("desktop.hidpi.points")} value={sizeLabel(facts.screen)} />
                            <Fact label={t("desktop.hidpi.pixels", { ratio: factorText(window.devicePixelRatio || 1) })} value={sizeLabel(facts.physical)} />
                            <Fact label={t("desktop.hidpi.asksOff")} value={sizeLabel(facts.off)} />
                            <Fact label={t("desktop.hidpi.asksOn")} value={sizeLabel(facts.on)} warn={facts.limited} />
                        </dl>
                        {facts.limited && facts.max && <p className="text-xs text-pretty text-warning">{t("desktop.hidpi.limited", { max: facts.max, wanted: sizeLabel(facts.wanted) })}</p>}
                    </section>
                )}

                <section className="space-y-2">
                    <h3 className="text-sm text-foreground">{t("desktop.hidpi.pixelTitle")}</h3>
                    {facts && !facts.matters && <p className="text-xs text-muted-foreground">{t("desktop.hidpi.example")}</p>}
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 sm:gap-4">
                        <Shot picture={<PixelGrid cells={COARSE} label={t("desktop.hidpi.off")} />} title={t("desktop.hidpi.off")}>{t("desktop.hidpi.offPixel", { n })}</Shot>
                        <Shot picture={<PixelGrid cells={FINE} label={t("desktop.hidpi.on")} />} title={t("desktop.hidpi.on")}>{t("desktop.hidpi.onPixel")}</Shot>
                    </div>
                </section>

                <section className="space-y-2">
                    <h3 className="text-sm text-foreground">{t("desktop.hidpi.resultTitle")}</h3>
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 sm:gap-4">
                        <Shot picture={<MiniDesktop scale={1} label={t("desktop.hidpi.resultScalesTitle")} />} title={t("desktop.hidpi.resultScalesTitle")}>{t("desktop.hidpi.resultScales")}</Shot>
                        <Shot picture={<MiniDesktop scale={0.5} label={t("desktop.hidpi.resultTinyTitle")} />} title={t("desktop.hidpi.resultTinyTitle")}>{t("desktop.hidpi.resultTiny")}</Shot>
                    </div>
                </section>

                <Callout tone="tip">{t("desktop.hidpi.advice")}</Callout>
            </div>
        </Modal>
    );
}

/** 開關旁的 ⓘ：`label` = 要不要把字也寫出來（表單裡寫，選單裡只有圖示）。/ The ⓘ beside the switch, with or without its words. */
export function HidpiInfoButton({ max = null, label = false, className, onOpen }: { max?: number | null; label?: boolean; className?: string; onOpen?: () => void }) {
    const { t } = useI18n();
    const [open, setOpen] = useState(false);
    return (
        <>
            <button
                type="button"
                onClick={() => {
                    onOpen?.();
                    setOpen(true);
                }}
                title={t("desktop.hidpi.what")}
                aria-label={t("desktop.hidpi.what")}
                className={cn("inline-flex shrink-0 items-center gap-1 rounded-md text-muted-foreground hover:text-foreground", label ? "text-xs" : "size-8 justify-center hover:bg-muted", className)}
            >
                <Info size={label ? 13 : 15} aria-hidden />
                {label && t("desktop.hidpi.what")}
            </button>
            <HidpiInfoDialog isOpen={open} onClose={() => setOpen(false)} max={max} />
        </>
    );
}
