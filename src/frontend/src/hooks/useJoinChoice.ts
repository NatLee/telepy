"use client";

/**
 * 建立頁「通道要在哪裡執行？」的選擇：放在表單與指令兩個畫面之上，記住上次選的裝置（不記 sudo）。
 * The create page's "where will the tunnel run?": kept above both the form and the command, with the last device
 * remembered (never sudo: `forgetSudo` is for the next device on the same page).
 */
import { useCallback, useState } from "react";
import { useStoredOnce } from "@/hooks/useStoredOnce";
import { parseChoice, storedChoice, type JoinChoice } from "@/lib/joinDevice";

export function useJoinChoice() {
    const [stored, remember] = useStoredOnce("telepy.joinDevice");
    const [picked, setPicked] = useState<JoinChoice | null>(null);
    const choice = picked ?? parseChoice(stored);
    const setChoice = useCallback((c: JoinChoice) => {
        setPicked(c);
        remember(storedChoice(c));
    }, [remember]);
    return { choice, setChoice, forgetSudo: () => setPicked({ ...choice, sudo: true }) };
}
