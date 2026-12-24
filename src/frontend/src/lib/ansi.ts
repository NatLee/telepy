/**
 * 終端機的顏色碼（ANSI SGR：`ESC[…m`）切成一段一段帶樣式的字（純函式）。範例輸出（`examples/catalogue.rs` 的 `output`）就是 CLI
 * 在終端機上印的樣子，顏色碼原封不動；網頁照這裡切好的樣式畫，不另外猜哪個字該上色。只認 CLI 會印的那幾種：
 * 重設、粗體、淡色、前景 8 色（含亮色）；其他的碼略過，字照印。
 * Terminal colour codes (ANSI SGR, `ESC[…m`) cut into styled runs (pure). The sample output (`output` in
 * examples/catalogue.rs) is what the CLI prints in a terminal, escapes and all; the web draws these runs instead of guessing
 * what to colour. Only what the CLI prints is understood: reset, bold, dim, the eight foreground colours (bright ones
 * too); other codes are skipped and the text still shows.
 */

export type AnsiColour = "black" | "red" | "green" | "yellow" | "blue" | "magenta" | "cyan" | "white";

export interface AnsiRun {
    text: string;
    bold?: boolean;
    dim?: boolean;
    fg?: AnsiColour;
}

const COLOURS: AnsiColour[] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
const SGR = /\x1b\[([0-9;]*)m/g;

/** 拿掉顏色碼後的字（排版、量寬度用）。/ The text without the escapes (for layout and widths). */
export function stripAnsi(s: string): string {
    return s.replace(SGR, "");
}

/**
 * 表格那樣的行（欄位之間兩個以上的空白）：折了欄位就對不齊。複製完那一行 `✓ scp  a → b` 的工具名稱後面也空兩格，那不是欄位。
 * A table-like line (columns two or more spaces apart), which must not wrap. A finished copy's `✓ scp  a → b` has two spaces
 * after the tool's name as well; those are not columns.
 */
export function isTabular(line: string): boolean {
    return /\S {2,}\S/.test(stripAnsi(line).replace(/^✓ [a-z]+ {2}(?=\S)/, "✓ "));
}

/** 一行切成帶樣式的片段；相鄰同樣式的會併起來，空字串不留。/ A line as styled runs; equal neighbours merge, empty text is dropped. */
export function ansiRuns(line: string): AnsiRun[] {
    const runs: AnsiRun[] = [];
    let style: Omit<AnsiRun, "text"> = {};
    let at = 0;
    const push = (text: string) => {
        if (!text) return;
        const last = runs[runs.length - 1];
        if (last && last.bold === style.bold && last.dim === style.dim && last.fg === style.fg) last.text += text;
        else runs.push({ text, ...style });
    };
    for (const m of line.matchAll(SGR)) {
        push(line.slice(at, m.index));
        at = m.index! + m[0].length;
        const codes = m[1] === "" ? [0] : m[1].split(";").map(Number);
        for (const c of codes) {
            if (c === 0) style = {};
            else if (c === 1) style = { ...style, bold: true };
            else if (c === 2) style = { ...style, dim: true };
            else if (c === 22) style = { ...style, bold: undefined, dim: undefined };
            else if (c === 39) style = { ...style, fg: undefined };
            else if (c >= 30 && c <= 37) style = { ...style, fg: COLOURS[c - 30] };
            else if (c >= 90 && c <= 97) style = { ...style, fg: COLOURS[c - 90] };
        }
        // 沒設定的鍵不留著，比較相鄰片段時才一致。/ Unset keys are dropped so neighbours compare equal.
        style = Object.fromEntries(Object.entries(style).filter(([, v]) => v !== undefined));
    }
    push(line.slice(at));
    return runs;
}
