"use client";

/**
 * 舊的 CLI 頁網址：telepy CLI 的說明（安裝與登入、所有指令、疑難排解）現在在「指令」那一頁（`/tunnels/cheatsheet?guide=…`，
 * `lib/sheetTree.movedCliPage`），這裡只把書籤和舊連結帶過去，`?tab=` 與 `?tunnel=` 照對應的走。
 * The old CLI page's URL: the telepy CLI's guide (install and sign in, all commands, troubleshooting) lives on the
 * Commands page now (`/tunnels/cheatsheet?guide=…`, `lib/sheetTree.movedCliPage`); this only carries bookmarks and old
 * links over, `?tab=` and `?tunnel=` mapped across.
 */
import { Suspense, useEffect } from "react";
import { useRouter, useSearchParams } from "next/navigation";
import { movedCliPage } from "@/lib/sheetTree";

function Moved() {
    const router = useRouter();
    const params = useSearchParams();
    const to = movedCliPage(params.get("tab"), params.get("tunnel"));
    useEffect(() => {
        router.replace(to);
    }, [router, to]);
    return null;
}

export default function CliPage() {
    // useSearchParams 需要 Suspense 邊界。/ useSearchParams needs a Suspense boundary.
    return (
        <Suspense fallback={null}>
            <Moved />
        </Suspense>
    );
}
