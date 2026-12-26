//! 範例：`telepy` 唯一一份。`<指令> --help` 結尾的 Examples、`telepy examples [主題|指令]`、網頁 CLI 頁的範例與指令表
//! 都從這裡來：網頁的 `src/frontend/src/lib/cliExamples.gen.ts` 由它產生（`UPDATE_CLI_EXAMPLES=1 npm test`），
//! `en.ts` 的 `cli.ex.<id>` / `cli.ex.<id>Note` / `cli.topic.<id>` 要跟這裡的英文一字不差（網頁的測試會比），指令速查頁的
//! telepy 指令也要跟這裡的轉發範例一樣（同一個測試）。每一行都會被 clap 解析一次（`tests.rs`），參數改了範例就跟著壞。
//! 佔位字：`<tunnel>`、`<account>`、`<tunnel2>`、`<label>`、`<group>`、`<snippet>`、`<url>`；網頁換成這個人自己的。
//! 改 `catalogue.rs` 要守的格式（網頁的測試用正規表示式讀它）：每個欄位一行、字串用一般的 `"…"`（不用 raw string）。
//!
//! The examples, once: the Examples at the end of `<command> --help`, `telepy examples [topic|command]`, and the web
//! CLI page's examples and command list all come from here. The web's `lib/cliExamples.gen.ts` is generated from it
//! (`UPDATE_CLI_EXAMPLES=1 npm test`), `en.ts`'s `cli.ex.<id>` / `cli.ex.<id>Note` / `cli.topic.<id>` must equal the
//! English here (the web test compares them), and the command sheet's telepy commands must match the forwarding
//! examples (same test). Every line is parsed by clap (`tests.rs`), so a changed flag breaks its examples.
//! Placeholders: `<tunnel>`, `<account>`, `<tunnel2>`, `<label>`, `<group>`, `<snippet>`, `<url>`; the web fills in
//! the person's own. Keep `catalogue.rs` in the format the web test reads with regexes: one field per line, plain `"…"` strings.

mod browse;
mod catalogue;
mod explain;
mod lookup;
mod mine;
mod page;
mod render;
#[cfg(test)]
mod tests;

pub use catalogue::{EXAMPLES, QUIET, TOPICS};
pub use lookup::invocations;
pub(crate) use lookup::examples_under;
use lookup::search;
pub use render::{attach, render, run};

pub struct Topic {
    pub id: &'static str,
    pub title: &'static str,
    /// 開頭一句（網頁的 `cli.topic.<id>Intro`）；空字串 = 沒有。/ An opening sentence (the web's `cli.topic.<id>Intro`); "" = none.
    pub intro: &'static str,
}

pub struct Example {
    /// 網頁的翻譯 key：`cli.ex.<id>`、`cli.ex.<id>Note`。/ The web's keys.
    pub id: &'static str,
    pub topic: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    /// 一行一條指令（shell 語法）。/ One shell line each.
    pub lines: &'static [&'static str],
    /// 要什麼：scope（一般的登入沒有的，標題旁會有標籤：`tunnels:join`、`tunnels:share` 這些要自己勾，`tunnels:manage` 只有
    /// API token 有）或 `ssh-key`（系統的 OpenSSH 用你的金鑰）。
    /// What it needs: a scope (one an ordinary sign-in lacks is tagged beside the title: `tunnels:join`, `tunnels:share` and
    /// the like are ticked by hand, `tunnels:manage` only a token has) or `ssh-key` (the system's OpenSSH logs in with your key).
    pub needs: &'static [&'static str],
    /// 終端機印出來的樣子（一行一個字串；空 = 沒有可看的輸出，例如互動式的指令）。真的跑出來的：SSH lab 上的
    /// `office-pi` / `nas-box`、帳號 `pi`、使用者 `alice`，路徑與伺服器位址換成示意的，太長的用 `…` 省略。
    /// 取樣的終端機是 78 格寬（句子在那裡折行、放不下的表格一筆一段）：印在範例底下縮兩格，剛好是 80 格的終端機。
    /// 範例有好幾行指令時，`$ ` 開頭的那行是指令。
    /// What the terminal prints (a string per line; empty = nothing worth showing, e.g. an interactive command). From
    /// real runs on the SSH lab (`office-pi` / `nas-box`, account `pi`, user `alice`) with paths and the server address
    /// made generic and long output cut with `…`. The sampling terminal is 78 columns wide (sentences wrap there and a
    /// table that does not fit becomes one block per row): printed under its example, indented two cells, that is an
    /// 80-column terminal. It is the layout for people, in its colours: SGR escapes
    /// (`\u{1b}[…m`, nothing else) as the CLI prints them in a terminal; `tests/samples.rs` takes the runs again
    /// after a layout change. `telepy examples --output` strips them when colour is off, the web draws them. With several commands, a line starting with `$ ` is a command.
    pub output: &'static [&'static str],
    /// 沒有範例輸出時，一次執行會看到什麼：`QUIET` 裡的一種（`shell`、`silent`…）；有輸出就是空字串。每個範例一定有
    /// 其中一個——有輸出，或說得出為什麼沒有。網頁照這個 id 顯示翻譯過的那句（`cli.quiet.<id>`）。
    /// What a run shows when there is no sample output: one kind from `QUIET` (`shell`, `silent`…); "" when there is
    /// output. Every example has one or the other: output, or the reason there is none. The web shows the translated
    /// sentence for the id (`cli.quiet.<id>`).
    pub quiet: &'static str,
}

/// `quiet` 那一句（英文）。/ The sentence for a `quiet` kind.
pub fn quiet_text(kind: &str) -> Option<&'static str> {
    QUIET.iter().find(|(id, _)| *id == kind).map(|(_, text)| *text)
}

/// 範例輸出取樣時終端機的寬度（`tests/samples.rs` 用同一個數字）。/ How wide the terminal is while the sample output is taken (`tests/samples.rs` uses the same number).
pub const SAMPLE_COLUMNS: usize = 78;
