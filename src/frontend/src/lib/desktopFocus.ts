/**
 * 遠端桌面的鍵盤焦點：焦點放在一個看不見的 textarea（輸入法要它）。在畫面上按滑鼠時，瀏覽器的預設動作會把焦點移到
 * 外框（可聚焦的 div），textarea 先 blur、我們再把焦點搶回來 —— 每點一下「點一下畫面就能打字」的提示就閃一次，
 * 中間按下的鍵也可能掉。兩個做法一起用：按下時擋掉預設的焦點移動，blur 也等一拍確認焦點真的離開了才算。
 * Keyboard focus for the remote desktop viewers lives in a hidden textarea. A mouse press on the picture made the
 * browser move focus to the focusable frame first, so the textarea blurred and was refocused on every click: the
 * "click the screen to type" hint flashed each time. Both viewers stop that default move and treat a blur as real
 * only when focus is still elsewhere a moment later.
 */

/** 這些元素上的按下照常（要能聚焦、能操作）。/ Presses on these keep their default. */
const INTERACTIVE = "button, a, input, select, textarea, [role='button'], [contenteditable='true']";

/** 外框的 mousedown：擋掉預設的焦點移動（控制項除外），把焦點放回輸入用的 textarea。/ The frame's mousedown handler. */
export function keepTypingFocus(ev: { target: EventTarget | null; preventDefault: () => void }, focus: () => void): void {
    const target = ev.target as { closest?: (selector: string) => unknown } | null;
    if (!target?.closest?.(INTERACTIVE)) ev.preventDefault();
    focus();
}

/**
 * textarea 的 blur：下一拍焦點還不在它身上才回報。回傳 [handler, cancel]。
 * A blur handler that reports only when focus is still elsewhere on the next task. Returns [handler, cancel].
 */
export function settledBlur(isFocused: () => boolean, onBlurred: () => void): [() => void, () => void] {
    let timer: ReturnType<typeof setTimeout> | null = null;
    const cancel = () => {
        if (timer !== null) clearTimeout(timer);
        timer = null;
    };
    const handler = () => {
        cancel();
        timer = setTimeout(() => {
            timer = null;
            if (!isFocused()) onBlurred();
        }, 0);
    };
    return [handler, cancel];
}
