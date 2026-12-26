"use client";

/**
 * 遠端畫面那一塊的位置：平常在頁面裡，佔滿視窗 / 全螢幕時搬到 `<body>` 底下。
 * - 為什麼要搬：那一塊蓋住視窗靠的是 `fixed inset-0`，而它在頁面裡的外層有好幾層 `overflow-hidden`（可調大小的面板、
 *   頁面的外框）。照規格這些外層裁不到 fixed 的後代，Chromium 與桌機的 WebKit 也的確不裁；iPhone 的 WebKit 卻會把它裁在
 *   外層的框裡：位置算的是整個視窗，畫出來只有分頁列下面那一塊，頁首與分頁列還留在上面。放到 `<body>` 底下就沒有外層可以裁它，
 *   也不必再把每一層的 z-index 往上抬。
 * - 怎麼搬：內容畫進一個自己建的元素（portal），搬的是那個元素，所以 React 的樹不變，連線、畫布、聲音都不會重來。
 * - `Placer` 排在內容前面：layout effect 由前往後跑，內容的 effect 量大小時那一塊已經在該在的地方。
 * Where a remote picture's block lives: in the page, and under `<body>` while it fills the window or the screen.
 * The block covers the window with `fixed inset-0`, and in the page it sits inside several `overflow-hidden` boxes
 * (the resizable panels, the page's frame). By the spec those cannot clip a fixed descendant, and Chromium and
 * desktop WebKit do not; WebKit on iPhone does: the block is laid out over the whole window but painted only inside
 * the box under the tabs, with the header and the tabs still above it. Under `<body>` there is nothing to clip it,
 * and no layer's z-index to raise. The content is drawn into an element of our own (a portal) and that element is
 * what moves, so React's tree stays as it is: the connection, the canvas and the sound carry on. `Placer` comes
 * before the content because layout effects run front to back: when the content's effects measure, the block is
 * already where it belongs.
 */
import { useEffect, useLayoutEffect, useState, type ComponentProps } from "react";
import { createPortal } from "react-dom";

function Placer({ host, slot, covering }: { host: HTMLElement; slot: HTMLElement; covering: boolean }) {
    useLayoutEffect(() => {
        const parent = covering ? document.body : slot;
        if (host.parentNode === parent) return;
        // 搬動會讓焦點掉回 body（鍵盤就打不進遠端了）：搬完放回去。/ Moving drops the focus to body (no more typing into the remote): put it back.
        const focused = document.activeElement instanceof HTMLElement && host.contains(document.activeElement) ? document.activeElement : null;
        parent.appendChild(host);
        focused?.focus({ preventScroll: true });
    }, [host, slot, covering]);
    return null;
}

function newHost(): HTMLElement | null {
    if (typeof document === "undefined") return null;
    const host = document.createElement("div");
    // 自己不佔版面：裡面那一塊的大小照舊由外層（或視窗）決定。/ No box of its own: the block is still sized by what is around it (or the window).
    host.style.display = "contents";
    host.dataset.coverHost = "";
    return host;
}

/**
 * 畫出那一塊（一個 `div`，屬性照傳）；`slotClassName` = 它在頁面裡的位置的樣子，預設不佔版面（`contents`）。
 * `place` = 頁面裡的位置由呼叫端給（換版面時同一塊可以從側欄搬到另一個畫面，不會重來）；給了就要等它在頁面裡（`null` 時不畫）。
 * Renders the block (a `div`, props passed on); `slotClassName` styles its place in the page, which by default has
 * no box of its own (`contents`). With `place` the caller says where in the page it lives, so one block can move between
 * two layouts without starting over; nothing is drawn while it is `null`.
 */
export function CoverHost({ covering, slotClassName, place, children, ...block }: { covering: boolean; slotClassName?: string; place?: HTMLElement | null } & ComponentProps<"div">) {
    // 位置的元素進了頁面才畫內容（ref 在子層的 effect 之後才有值，所以用 state 接）。
    // The content is drawn once the place is in the page (a ref is only set after the children's effects, hence state).
    const [own, setOwn] = useState<HTMLDivElement | null>(null);
    const slot = place === undefined ? own : place;
    const [host] = useState(newHost);
    useEffect(() => () => host?.remove(), [host]);
    return (
        <div ref={setOwn} className={slotClassName ?? "contents"} data-cover-slot={covering ? "empty" : "held"}>
            {host &&
                slot &&
                createPortal(
                    <>
                        <Placer host={host} slot={slot} covering={covering} />
                        <div {...block}>{children}</div>
                    </>,
                    host,
                )}
        </div>
    );
}
