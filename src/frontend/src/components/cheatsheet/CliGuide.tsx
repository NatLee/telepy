"use client";

/**
 * 「指令」頁右邊的 telepy CLI 說明（以前是另一頁 `/tunnels/cli`）：安裝與登入（三步，一次一步，畫成你的電腦 ─ Telepy ─
 * 裝置那條路）、所有指令（可搜尋，每列展開呼叫它的範例）、疑難排解（`telepy doctor`、Tab 補完、環境變數）。放在這一頁
 * 是因為人來這裡找的是「這件事怎麼做」；想用 telepy 的話，怎麼裝就在同一個地方，不必換頁。資料是 `useCliPage`（只有顯示
 * 這塊時才讀）；積木還是 `components/cli/` 那幾個。
 * The telepy CLI's guide on the right of the Commands page (once a page of its own, `/tunnels/cli`): install and sign
 * in (three steps, one at a time, drawn as the path your computer ─ Telepy ─ device), all commands (searchable, each
 * row unfolding the examples that call it) and troubleshooting (`telepy doctor`, Tab completion, environment
 * variables). It is on this page because people come here for "how do I do this"; if they want telepy, how to
 * install it is in the same place. The data is `useCliPage` (read only while this is shown); the blocks are still the
 * ones in `components/cli/`.
 */
import React, { useState } from "react";
import { ExternalLink, Info } from "lucide-react";
import { CliFlowDialog } from "@/components/cli/CliFlowDialog";
import { CliCommands, CliEnvironment } from "@/components/cli/CliReference";
import { CliStart } from "@/components/cli/CliStart";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { useCliPage } from "@/hooks/useCliPage";
import { CLI_RELEASES_URL } from "@/lib/cliGuide";
import { useI18n } from "@/lib/i18n";
import { GUIDE_TITLE, type GuideId } from "@/lib/sheetTree";
import type { TranslationKey } from "@/locales/en";

const GUIDE_WHAT: Record<GuideId, TranslationKey> = { install: "cli.subtitle", commands: "sheet.guide.commandsWhat", help: "cli.env.description" };

export function CliGuide({ guide, onExamples }: { guide: GuideId; onExamples: () => void }) {
    const { t } = useI18n();
    const page = useCliPage();
    const [howOpen, setHowOpen] = useState(false);
    const headId = React.useId();
    const signedIn = (page.signIns?.length ?? 0) > 0;
    return (
        <section className="min-w-0 space-y-4" aria-labelledby={headId}>
            {/* 標題區至少留 16rem：兩顆按鈕放不下就換到下一行。/ The title block keeps 16rem: the two buttons wrap below when they don't fit. */}
            <header className="flex flex-wrap items-end gap-x-4 gap-y-3">
                <div className="min-w-0 flex-[1_1_16rem] space-y-1">
                    <h2 id={headId} className="text-lg font-semibold tracking-tight text-foreground">{t(GUIDE_TITLE[guide])}</h2>
                    <p className="text-sm leading-relaxed text-muted-foreground">{t(GUIDE_WHAT[guide])}</p>
                </div>
                {guide === "install" && (
                    <div className="flex max-w-full flex-wrap items-center gap-2">
                        <Button variant="outline" size="sm" onClick={() => setHowOpen(true)}>
                            <Info size={15} /> {t("cli.how")}
                        </Button>
                        <Button variant="outline" size="sm" asChild>
                            <a href={CLI_RELEASES_URL} target="_blank" rel="noopener noreferrer">
                                {t("cli.downloads")}
                                <ExternalLink size={12} className="opacity-60" aria-hidden />
                            </a>
                        </Button>
                    </div>
                )}
            </header>
            <CliFlowDialog isOpen={howOpen} onClose={() => setHowOpen(false)} signedIn={signedIn} keyCount={page.keyCount} />
            {!page.browserSignIn && !page.tokensOn && <Callout tone="warning">{t("cli.bothOff")}</Callout>}
            {guide === "install" && (
                <CliStart
                    base={page.base}
                    username={page.username}
                    platform={page.platform}
                    setPlatform={page.setPlatform}
                    signIns={page.signIns}
                    browserSignIn={page.browserSignIn}
                    tokensOn={page.tokensOn}
                    keyCount={page.keyCount}
                    tunnel={page.context.tunnel}
                    hasTunnels={page.loading || page.tunnels.length > 0}
                    onMoreExamples={onExamples}
                />
            )}
            {guide === "commands" && <CliCommands context={page.context} />}
            {guide === "help" && <CliEnvironment base={page.base} username={page.username} os={page.platform?.os ?? "macos"} />}
        </section>
    );
}
