/**
 * 三種埠轉發的資料（純資料，沒有 React）：範例用的數字與每種用哪個指令。`components/flow/ForwardKinds.tsx` 畫它們，
 * `cliExamples.test.ts` 把同一份資料連同那張圖產生成 CLI 的 `src/cli/src/examples/explain.gen.json`，所以只有這一份。
 * The three kinds of port forwarding as plain data (no React): the example numbers and which command each kind uses.
 * `components/flow/ForwardKinds.tsx` draws them and `cliExamples.test.ts` writes the same data, with that diagram,
 * into the CLI's `src/cli/src/examples/explain.gen.json`, so there is one copy.
 */

export type ForwardKind = "local" | "remote" | "socks";

export interface ForwardValues {
    local: { local: string; host: string; port: string };
    remote: { remote: string; local: string };
    socks: { local: string };
}

/** 跟 CLI 範例（`examples/catalogue.rs` 的 forward / forwardRemote / forwardSocks）同一組數字。/ The same numbers as the CLI examples. */
export const EXAMPLE_FORWARD_VALUES: ForwardValues = {
    local: { local: "8080", host: "localhost", port: "80" },
    remote: { remote: "9000", local: "3000" },
    socks: { local: "1080" },
};

/** 每種用哪個指令（圖的右上角）。/ Which command each kind uses (the diagram's top right). */
export const FORWARD_VIA: Record<ForwardKind, string> = { local: "telepy forward · telepy ssh -L", remote: "telepy ssh -R", socks: "telepy ssh -D" };
