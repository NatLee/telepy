//! 範例的逐段說明與每個主題的路徑圖。資料是 `explain.gen.json`：網頁那幾張表（`lib/cliParts.ts` 每一段是什麼、
//! `lib/topicScenes.ts` 每個主題走哪條路、`ForwardKinds` 埠轉發的三個方向）連同三種語言的字產生的，不要手改
//! （`UPDATE_CLI_EXAMPLES=1 node --test src/lib/cliExamples.test.ts`，在 `src/frontend`）。網頁與終端機說的是同一份。
//!
//! What each part of an example is, and the path each topic takes. The data is `explain.gen.json`, generated from the
//! web's own tables (`lib/cliParts.ts` for the parts, `lib/topicScenes.ts` for the paths, `ForwardKinds` for the three
//! directions of port forwarding) with their words in three languages; never edited by hand
//! (`UPDATE_CLI_EXAMPLES=1 node --test src/lib/cliExamples.test.ts` in `src/frontend`). The web and the terminal say
//! the same thing.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

use super::Example;
use crate::lang::{self, Lang};

/// 一句話的三種語言。/ A sentence in the three languages.
#[derive(Debug, Default, Deserialize)]
pub struct Said {
    en: String,
    #[serde(rename = "zh-TW")]
    zh_tw: String,
    ja: String,
}

impl Said {
    /// 這次執行的語言的那一句。/ The one for this run's language.
    pub fn get(&self) -> &str {
        match lang::current() {
            Lang::En => &self.en,
            Lang::ZhTw => &self.zh_tw,
            Lang::Ja => &self.ja,
        }
    }
}

/// 路上的一站。/ A stop on the path.
#[derive(Debug, Deserialize)]
pub struct Node {
    pub title: Said,
    /// 它在這裡是做什麼的。/ What it does here.
    pub sub: Option<Said>,
    /// 它在哪個埠（`localhost:8080`、`:80`）。/ The port it is at.
    pub port: Option<String>,
    /// 先開始連的那一方。/ The one that connects first.
    #[serde(default)]
    pub starts: bool,
}

/// 兩站之間那一段。/ The stretch between two stops.
#[derive(Debug, Deserialize)]
pub struct Link {
    pub label: Option<Said>,
    /// 連線是從右邊那一站往左邊去的。/ The connection goes from the stop on the right to the one on the left.
    #[serde(default)]
    pub back: bool,
    /// 這一段是通道（經過 Telepy）。/ This stretch is the tunnel (it goes through Telepy).
    #[serde(default)]
    pub tunnel: bool,
}

/// 一條路：`links[i]` 連著 `nodes[i]` 與 `nodes[i + 1]`。/ A path: `links[i]` joins `nodes[i]` and `nodes[i + 1]`.
#[derive(Debug, Default, Deserialize)]
pub struct Path {
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
}

/// 指令的一片：有 `label` 的是說得出「這是什麼」的一段。/ A piece of a command line; one with a `label` is a part that can be explained.
#[derive(Debug, Deserialize)]
pub struct Piece {
    pub text: String,
    /// 前面有沒有空白。/ Whether a blank comes before it.
    pub space: bool,
    pub label: Option<Said>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Topic {
    /// 這類指令是做什麼的。/ What these commands are for.
    pub what: Said,
    pub path: Path,
}

/// 埠轉發的一個方向。/ One direction of port forwarding.
#[derive(Debug, Default, Deserialize)]
pub struct Kind {
    pub what: Said,
    pub path: Path,
}

#[derive(Debug, Default, Deserialize)]
struct Forward {
    /// 範例 id → 它自己的圖與那一句：數字是它指令裡的（圖就畫在指令正上方，不能是別的範例的數字）。
    /// Example id → its own picture and sentence, with the numbers of its command (the picture sits right above the
    /// command, so they cannot be another example's).
    #[serde(default)]
    paths: HashMap<String, Kind>,
}

/// 圖上自己的字。/ The diagrams' own words.
#[derive(Debug, Default, Deserialize)]
pub struct Words {
    /// 先開始連的那一方底下寫的。/ Written under the one that connects first.
    pub starts: Said,
}

#[derive(Debug, Default, Deserialize)]
pub struct Explained {
    topics: HashMap<String, Topic>,
    forward: Forward,
    #[serde(default)]
    pub words: Words,
    /// 範例 id → 每一行指令的幾片。/ Example id → the pieces of each of its command lines.
    examples: HashMap<String, Vec<Vec<Piece>>>,
}

impl Explained {
    /// 這個範例的指令走哪條路，以及說明它的那一句：埠轉發的每個範例有自己的，其他看主題。
    /// The path this example's commands take, and the sentence about it: its own for a port forwarding example, its topic's otherwise.
    pub fn path_of(&self, ex: &Example) -> Option<(&Path, &Said)> {
        let own = self.forward.paths.get(ex.id);
        own.map(|k| (&k.path, &k.what)).or_else(|| self.topics.get(ex.topic).map(|t| (&t.path, &t.what))).filter(|(path, _)| !path.nodes.is_empty())
    }

    /// 這個範例第幾行的幾片；資料跟不上（行數不一樣）就沒有，那一行照原樣印。
    /// The pieces of this example's nth line; none when the data is behind (another number of lines), and the line is printed as it is.
    pub fn pieces_of(&self, ex: &Example, line: usize) -> Option<&[Piece]> {
        let lines = self.examples.get(ex.id).filter(|lines| lines.len() == ex.lines.len())?;
        lines.get(line).map(Vec::as_slice)
    }
}

/// 讀不懂就是空的（每一頁照樣畫得出來，只是沒有圖與逐段說明）；測試保證讀得懂。
/// Empty when it cannot be read (every page still draws, without the path and the parts); a test makes sure it can.
pub fn data() -> &'static Explained {
    static DATA: OnceLock<Explained> = OnceLock::new();
    DATA.get_or_init(|| parse().unwrap_or_default())
}

pub(super) fn parse() -> serde_json::Result<Explained> {
    serde_json::from_str(include_str!("explain.gen.json"))
}
