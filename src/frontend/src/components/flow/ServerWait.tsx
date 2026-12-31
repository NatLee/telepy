"use client";

/**
 * 等伺服器做完一件久一點的事：它說正在做什麼、多久了；請求被代理切斷，就說伺服器還在繼續。很快就好的什麼都不顯示；該出現時
 * 展開、做完時收起，下面的東西不會一下子跳開。狀態來自 `hooks/useWaits.ts`，句子在 `lib/waits.ts`。
 * Waiting for the server to finish something that takes a while: what it says it is doing and for how long; that it goes
 * on, when a proxy cut the request. Something quick shows nothing; the line unfolds when it is due and folds away at the
 * end, so what is below doesn't jump. The state comes from `hooks/useWaits.ts`, the sentences from `lib/waits.ts`.
 */
import { useEffect, useState } from "react";
import { useList } from "@/components/keys/KeySource";
import { useNow } from "@/hooks/useNow";
import { formatBytes } from "@/lib/fileManager";
import { useI18n } from "@/lib/i18n";
import { waitStage } from "@/lib/waitLine";
import { waitSays, WAITS, type Wait, type WaitFor } from "@/lib/waits";
import { FOLD_MS, FoldAway } from "./FoldAway";
import { Aloud, WaitLine } from "./WaitLine";

interface LineProps {
    what: WaitFor;
    wait: Wait;
    /** 窄的地方，或是同一頁的第二份：不說為什麼會久。/ For a narrow place or a second copy on the page: it doesn't say why it can take long. */
    brief?: boolean;
    /** 同一頁的第二份：螢幕閱讀器不再唸，被切斷的事也只由第一份說。/ A second copy on the page: a screen reader doesn't say it again, and only the first tells that the request was cut. */
    silent?: boolean;
    /** 裡面的間距也放這裡（一起收掉）。/ Space around it goes here too (it folds with it). */
    className?: string;
}

/** 現在這一步的句子、第幾個、傳了多少，以及被切斷了沒有。/ The sentence for this step, which one of how many, how much was sent, and whether it was cut. */
function useSays({ what, wait }: Pick<LineProps, "what" | "wait">) {
    const { t, locale } = useI18n();
    const list = useList();
    const { key, accounts, name, part, count, bytes, done } = waitSays(what, wait.step);
    const { start, hint, count: ofAll, soFar } = WAITS[what];
    const numbers: string[] = [];
    const counted = count?.of === null ? soFar : ofAll;
    if (count && counted) numbers.push(t(counted, { n: count.n.toLocaleString(locale), of: count.of?.toLocaleString(locale) ?? "" }));
    if (bytes) numbers.push(`${formatBytes(bytes.n)} / ${formatBytes(bytes.of)}`);
    const says = t(key, { accounts: list(accounts), name, part: part ? t(part) : "" });
    return {
        says,
        /** 唸出來的：不一個一個唸檔名。/ What is read out: not one file name after another. */
        spoken: name ? t(start) : says,
        numbers,
        done,
        note: wait.cut ? t("waits.cut") : null,
        hint: t(hint),
    };
}

/** 只有那一行，馬上就在：給本來就有一句話的地方換上。/ The line alone, there at once: for a place that has a sentence anyway. */
export function ServerWaitLine({ what, wait, brief = false, silent = false, aloud = !silent, className }: LineProps & {
    /** 由這一行自己唸。/ This line itself is what a screen reader says. */
    aloud?: boolean;
}) {
    const { says, numbers, done, note, hint } = useSays({ what, wait });
    return (
        <WaitLine since={wait.since} atOnce silent={!aloud} className={className} numbers={numbers} done={done} note={silent ? undefined : note} hint={brief ? undefined : hint}>
            {says}
        </WaitLine>
    );
}

export function ServerWait({ wait, ...line }: Omit<LineProps, "wait"> & { wait: Wait | null }) {
    // 做完了還留著最後的樣子，收起來的那半秒才不是空的。/ Kept as it was last while it folds away, or it would fold empty.
    const [last, setLast] = useState(wait);
    if (wait && wait !== last) setLast(wait);
    useEffect(() => {
        if (wait || !last) return;
        const gone = setTimeout(() => setLast(null), FOLD_MS);
        return () => clearTimeout(gone);
    }, [wait, last]);
    return last && <Folding key={last.run} wait={last} over={!wait} {...line} />;
}

/** 對話框頁尾裡、按鈕上面（`Modal` 的 `footer`）：一直看得到，內容高的時候會捲走。/ In a dialog's footer (`Modal`), above its buttons, where it can always be seen: what is in the body may be scrolled away. */
export function FooterWait(line: Pick<LineProps, "what"> & { wait: Wait | null }) {
    return (
        <div className="-mb-2 basis-full">
            <ServerWait {...line} className="pb-3" />
        </div>
    );
}

function Folding({ over, ...line }: LineProps & { over: boolean }) {
    const open = waitStage(line.wait.since, useNow(500)) !== "none" && !over;
    const { spoken, note } = useSays(line);
    return (
        <div className="relative my-0">
            {/* 要唸的在外面，一直都在：收著的那塊唸不到，展開時已經在裡面的字也不會補唸。/ What is said aloud is out here, where it always is: nothing in a folded block is read out, nor what is already in it when it unfolds. */}
            {!line.silent && [spoken, note].map((said, i) => <Aloud key={i}>{open && said}</Aloud>)}
            {/* 等到一半才換到這裡的也是展開，不是突然出現。/ One that moves here half way through unfolds too, instead of popping up. */}
            <FoldAway open={open} clip className="starting:grid-rows-[0fr] starting:opacity-0">
                <ServerWaitLine {...line} aloud={false} />
            </FoldAway>
        </div>
    );
}
