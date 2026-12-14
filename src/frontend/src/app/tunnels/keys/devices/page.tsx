"use client";

/**
 * 舊網址（以前的「放到裝置」子頁）：換成金鑰頁的對照表，其他參數照舊（`?device=` 仍會打開那台；CLI 印的就是這個網址）。
 * 用取代，不多一筆瀏覽紀錄。
 * The old URL (the former "On devices" sub-page): becomes the keys page's matrix with the other parameters kept
 * (`?device=` still opens that device; the CLI prints this URL). Replaced, so no extra history entry.
 */
import { useEffect } from "react";
import { useRouter } from "next/navigation";
import { keysViewHref } from "@/hooks/useKeysView";

export default function OldKeyDevicesPage() {
    const router = useRouter();
    useEffect(() => {
        router.replace(keysViewHref("/tunnels/keys", window.location.search, "matrix"), { scroll: false });
    }, [router]);
    return null;
}
