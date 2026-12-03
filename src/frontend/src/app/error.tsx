"use client";

/**
 * 頁面畫到一半出錯時的畫面（Next 的 error boundary）：Tapi 嚇一跳、一句說明、「再試一次」重畫這一頁。
 * 側欄與頁首在 layout 裡，不受影響。
 * What a page shows when it breaks while rendering (Next's error boundary): Tapi startled, a line of
 * text, and "Try again", which renders the page again. The sidebar and header live in the layout and stay.
 */
import { useEffect } from "react";
import Link from "next/link";
import { RotateCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tapi } from "@/components/brand/Tapi";
import { useI18n } from "@/lib/i18n";

export default function PageError({ error, reset }: { error: Error & { digest?: string }; reset: () => void }) {
    const { t } = useI18n();
    useEffect(() => {
        console.error(error);
    }, [error]);
    return (
        <div className="grid min-h-[60dvh] place-items-center px-4 py-16">
            <div className="flex w-full max-w-md flex-col items-center text-center">
                <Tapi pose="surprised" size="6rem" />
                <h1 className="mt-5 text-xl text-foreground">{t("ui.pageError.title")}</h1>
                <p className="mt-2 text-sm leading-relaxed text-muted-foreground">{t("ui.pageError.body")}</p>
                <div className="mt-6 flex flex-wrap justify-center gap-2">
                    <Button onClick={reset}>
                        <RotateCw size={15} /> {t("ui.pageError.retry")}
                    </Button>
                    <Button asChild variant="outline">
                        <Link href="/tunnels">{t("notFound.home")}</Link>
                    </Button>
                </div>
            </div>
        </div>
    );
}
