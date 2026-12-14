"use client";

/**
 * 舊網址（以前的「金鑰群組」子頁）：群組現在就是金鑰頁的分段，換成金鑰頁，其他參數照舊；用取代，不多一筆瀏覽紀錄。
 * The old URL (the former "Key groups" sub-page): groups are now the keys page's sections, so it becomes the keys page
 * with the other parameters kept; replaced, so no extra history entry.
 */
import { useEffect } from "react";
import { useRouter } from "next/navigation";
import { keysViewHref } from "@/hooks/useKeysView";

export default function OldKeyGroupsPage() {
    const router = useRouter();
    useEffect(() => {
        router.replace(keysViewHref("/tunnels/keys", window.location.search, "keys"), { scroll: false });
    }, [router]);
    return null;
}
