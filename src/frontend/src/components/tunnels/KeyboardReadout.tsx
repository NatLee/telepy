"use client";

/**
 * 手機鍵盤的診斷數字：網址加 `kbdebug=1` 才出現，畫在看得到的範圍頂端。iPhone 上回報的視窗數字和實際畫面對不上時，
 * 截一張圖就知道是哪一個數字不對（電腦上的模擬重現不了）。顯示的是程式裡的名稱與數字，不翻譯。
 * Diagnostic numbers for the phone keyboard: shown only with `kbdebug=1` in the address, at the top of the visible
 * area. When an iPhone's reported viewport and the real screen disagree, one screenshot shows which number is off
 * (desktop emulation cannot reproduce it). It shows code names and numbers, not translated.
 */
import { useEffect, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";

const noSubscribe = () => () => undefined;
const wanted = () => new URLSearchParams(window.location.search).get("kbdebug") === "1";

function read(): string {
    const vv = window.visualViewport;
    const bar = document.querySelector("[data-mobile-keyboard] > div")?.getBoundingClientRect();
    const area = document.querySelector("[data-kb-area]")?.getBoundingClientRect();
    const r = (n: number | undefined) => (n === undefined ? "-" : Math.round(n * 10) / 10);
    const standalone = window.matchMedia("(display-mode: standalone)").matches;
    return [
        `inner ${window.innerWidth}×${window.innerHeight}  screen ${screen.width}×${screen.height}  dpr ${window.devicePixelRatio}  ${standalone ? "standalone" : "tab"}`,
        `vv h ${r(vv?.height)}  top ${r(vv?.offsetTop)}  pageTop ${r(vv?.pageTop)}  scale ${r(vv?.scale)}  edge ${r(vv ? vv.offsetTop + vv.height : undefined)}`,
        `scrollY ${r(window.scrollY)}  doc ${document.documentElement.scrollHeight}  client ${document.documentElement.clientHeight}`,
        `bar ${r(bar?.top)}–${r(bar?.bottom)}  area bottom ${r(area?.bottom)}  kb-offset ${getComputedStyle(document.documentElement).getPropertyValue("--kb-offset") || "-"}`,
    ].join("\n");
}

export function KeyboardReadout() {
    const on = useSyncExternalStore(noSubscribe, wanted, () => false);
    const [text, setText] = useState("");
    const [top, setTop] = useState(0);
    useEffect(() => {
        if (!on) return;
        const id = window.setInterval(() => {
            setText(read());
            setTop(window.visualViewport?.offsetTop ?? 0);
        }, 250);
        return () => window.clearInterval(id);
    }, [on]);
    if (!on || !text) return null;
    return createPortal(
        <pre className="pointer-events-none fixed inset-x-1 z-[60] whitespace-pre-wrap rounded bg-black/80 p-1.5 font-mono text-[0.625rem] leading-tight text-white" style={{ top: top + 4 }} aria-hidden>
            {text}
        </pre>,
        document.body,
    );
}
