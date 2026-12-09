/**
 * 遠端瀏覽器向顯示伺服器要多大的桌面（純函式）。KasmVNC 的網頁端會要「畫面元素的大小」，在大螢幕全螢幕時就是整個螢幕；
 * 畫面是在 Telepy 伺服器上算的，所以超過網站上限（`remote_browser_max_resolution`，長邊）的要求在這裡等比縮小，
 * 再由畫面元件放大到框的大小。後端中繼會再縮一次（`remote_browser::clamp_set_desktop_size`），算式一樣。
 * How big a desktop the remote browser asks its display server for (pure). KasmVNC's web client asks for the size
 * of its screen element, which in full screen on a large monitor is the whole screen; the picture is rendered on
 * the Telepy server, so a request above the site's limit (`remote_browser_max_resolution`, longer side) is scaled
 * down here keeping its shape, and the viewer enlarges the picture to the frame. The backend relay scales again
 * with the same arithmetic.
 */

/** KasmVNC `_screenSize()` 的回傳。/ What KasmVNC's `_screenSize()` returns. */
export interface ScreenSize {
    w: number;
    h: number;
    scale: number;
}

/** 和後端 `desktop::clamp_size` 一樣的下限。/ The backend's minimum side. */
const MIN_SIDE = 200;

/** 長邊超過 `max` 就等比縮到 `max`；`max` 不明（舊後端）就原樣。/ Scale down to `max` on the longer side; unknown `max` = untouched. */
export function clampScreenSize(size: ScreenSize, max: number | null | undefined): ScreenSize {
    if (!max || !Number.isFinite(max) || max <= 0) return size;
    const long = Math.max(size.w, size.h);
    if (long <= max) return size;
    const f = max / long;
    const side = (v: number) => Math.min(max, Math.max(MIN_SIDE, Math.round(v * f)));
    return { w: side(size.w), h: side(size.h), scale: size.scale };
}

/** 開始時後端回的上限；不是合理的數字（舊後端沒有這個欄位）就是 null。/ The limit from the start answer, or null. */
export function maxResolutionOf(v: unknown): number | null {
    return typeof v === "number" && Number.isFinite(v) && v >= MIN_SIDE ? Math.round(v) : null;
}
