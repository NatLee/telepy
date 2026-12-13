/**
 * 手機的系統鍵盤開著沒、特殊鍵列與終端機要往上抬多少；規則在 lib/keyboardViewport.ts。只在手機寬度（<768px）計算。
 * Whether the phone's keyboard is open and how far the accessory bar and the terminal are lifted; the rules are in
 * lib/keyboardViewport.ts. Phone widths (<768px) only.
 */
import { useEffect, useState } from "react";
import { keyboardViewport, type KeyboardViewport } from "@/lib/keyboardViewport";

const MOBILE_MAX_WIDTH = 768;
const CLOSED: KeyboardViewport = { open: false, offset: 0 };

export function useKeyboardViewport(): KeyboardViewport {
    const [state, setState] = useState<KeyboardViewport>(CLOSED);

    useEffect(() => {
        const vv = typeof window !== "undefined" ? window.visualViewport : null;
        if (!vv) return;

        const update = () => {
            const next = window.innerWidth >= MOBILE_MAX_WIDTH ? CLOSED : keyboardViewport(window.innerHeight, vv.height, vv.offsetTop);
            setState((prev) => (prev.open === next.open && prev.offset === next.offset ? prev : next));
        };

        update();
        vv.addEventListener("resize", update);
        vv.addEventListener("scroll", update);
        window.addEventListener("resize", update);
        return () => {
            vv.removeEventListener("resize", update);
            vv.removeEventListener("scroll", update);
            window.removeEventListener("resize", update);
        };
    }, []);

    return state;
}
