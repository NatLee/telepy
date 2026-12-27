/**
 * 載入一個外部 script，等它裝好要的東西。同一份只放一個標籤，路上又有人要就等同一次（`next/script` 的 `onReady` 不會叫到
 * 後來的那個）；沒載到就把標籤拿掉，下一個要的人再試，不用重新整理。
 * Loads an external script and waits for what it installs. One tag per script: whoever asks while it is on its way waits for
 * the same one (`next/script` never calls the later one's `onReady`). One that couldn't be loaded is taken out again, and the
 * next who asks tries anew, without a reload.
 */
const wanted = new Map<string, Promise<unknown>>();

/** `installed`：它裝好的東西，還沒有就回 null / undefined。/ `installed`: what it installs, null / undefined until it is there. */
export function loadScript<T>(src: string, installed: () => T | null | undefined): Promise<T> {
    const there = installed();
    if (there != null) return Promise.resolve(there);
    const onItsWay = wanted.get(src) as Promise<T> | undefined;
    if (onItsWay) return onItsWay;
    const tag = document.createElement("script");
    const loaded = new Promise<T>((resolve, reject) => {
        tag.src = src;
        tag.async = true;
        tag.onload = () => {
            const it = installed();
            if (it != null) resolve(it);
            else reject(new Error(`${src} did not install what it should`));
        };
        tag.onerror = () => reject(new Error(`${src} failed to load`));
        document.head.appendChild(tag);
    }).catch((e) => {
        wanted.delete(src);
        tag.remove();
        throw e;
    });
    wanted.set(src, loaded);
    return loaded;
}
