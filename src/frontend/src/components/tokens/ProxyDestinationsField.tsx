"use client";

/**
 * 建立 token 時（個人與通道 token），勾了 `proxy:use` 才出現：裝置代理可以連到任何地方，或只准清單上的 `host:port`。
 * 清單由 Telepy 在碰到裝置之前就檢查，所以裝置的 sshd 全開也一樣有效。瀏覽器（`browser:use`）與區網掃描
 * （`network:scan`）不受清單限制——這裡一直寫著，勾了它們時用警告色。規則與正規化在 `lib/proxyDestinations`（有測試）。
 * Shown in both token dialogs once `proxy:use` is ticked: the device proxy may go anywhere, or only to the listed
 * `host:port`s. Telepy checks the list before the device is touched, so it holds however open the device's sshd is.
 * The browser (`browser:use`) and LAN scans (`network:scan`) are not limited by it — always said here, in the warning
 * tone when they are ticked. Rules and normalizing live in `lib/proxyDestinations` (tested).
 */
import React from "react";
import { TriangleAlert } from "lucide-react";
import { Section } from "@/components/ui/section";
import { Segmented } from "@/components/ui/segmented";
import { Textarea } from "@/components/ui/textarea";
import { useI18n } from "@/lib/i18n";
import { unlistedScopes } from "@/lib/apiTokens";
import { MAX_DESTINATIONS, parseDestinations } from "@/lib/proxyDestinations";

export function ProxyDestinationsField({
    mode,
    text,
    onMode,
    onText,
    scopes,
    error,
}: {
    mode: "any" | "only";
    text: string;
    onMode: (m: "any" | "only") => void;
    onText: (s: string) => void;
    scopes: readonly string[];
    error?: string;
}) {
    const { t, tn } = useI18n();
    const parsed = parseDestinations(text);
    const unlimited = unlistedScopes(scopes);
    const code = (s: string) => (
        <code key={s} className="font-mono text-[0.75rem]">
            {s}
        </code>
    );
    return (
        // 字少：標題 + 選擇 + 輸入框 + 一行格式；為什麼與怎麼比對在權限地圖的 ⓘ。/ Few words: title, choice, box, one format line; the why and how are behind the map's ⓘ.
        <Section as="h3" title={t("tokens.dest.title")}>
            <Segmented
                fullWidth
                size="sm"
                aria-label={t("tokens.dest.title")}
                value={mode}
                onChange={onMode}
                options={[
                    { value: "any", label: t("tokens.dest.any") },
                    { value: "only", label: t("tokens.dest.only") },
                ]}
            />
            {mode === "only" ? (
                <div className="space-y-1.5">
                    <Textarea
                        value={text}
                        onChange={(e) => onText(e.target.value)}
                        rows={2}
                        spellCheck={false}
                        autoCapitalize="off"
                        autoCorrect="off"
                        className="font-mono text-sm"
                        placeholder={"postgres:5432\ncache.lan:*"}
                        aria-label={t("tokens.dest.only")}
                        aria-invalid={parsed.invalid.length > 0 || parsed.tooMany || undefined}
                        data-testid="proxy-destinations"
                    />
                    <p className="text-xs leading-relaxed text-muted-foreground">{t("tokens.dest.formatShort")}</p>
                    {parsed.invalid.length > 0 && <p className="text-xs text-destructive">{t("tokens.dest.invalid", { list: parsed.invalid.join(", ") })}</p>}
                    {parsed.tooMany && <p className="text-xs text-destructive">{t("tokens.dest.tooMany", { count: MAX_DESTINATIONS })}</p>}
                </div>
            ) : null}
            {error && <p className="text-xs text-destructive">{error}</p>}
            {/* 只在清單模式又勾了瀏覽器 / 掃描時提醒：它們不受清單限制（平常的說明在 ⓘ）。
                Only when a list is on and the browser / scan is ticked: they are not limited by it (the general note is behind the ⓘ). */}
            {mode === "only" && unlimited.length > 0 && (
                <p className="flex items-start gap-1.5 text-xs leading-relaxed text-warning" data-testid="proxy-destinations-scope">
                    <TriangleAlert size={12} className="mt-0.5 shrink-0" aria-hidden />
                    <span>{tn("tokens.dest.notBrowserTicked", { list: <>{unlimited.map((s, i) => [i > 0 ? " · " : null, code(s)])}</> })}</span>
                </p>
            )}
        </Section>
    );
}
