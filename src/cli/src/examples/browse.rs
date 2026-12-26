//! `telepy examples` 在終端機裡：照主題分組的清單，選一個就翻到它那一頁（[`super::page`]），左右換同一個主題的上一個／
//! 下一個，Esc 回清單，Enter 把它印在原本的畫面上離開。整段都在同一個畫面上，中間不回原本的畫面。
//!
//! `telepy examples` in a terminal: the list grouped by topic; a pick turns to that example's page ([`super::page`]),
//! left and right go to the one before or after it in its topic, Esc goes back to the list, and Enter leaves with the
//! example printed on the screen that was there. All of it on the one other screen, with no trip back in between.

use anyhow::Result;

use super::mine::Mine;
use super::{page, Example, EXAMPLES, TOPICS};
use crate::lang::{self, noun};
use crate::pick::{self, Cell, Frame, Key, List, Look, Row, Screen, Step, Words};
use crate::color;

/// 清單，或翻開的那一頁。/ The list, or the page that is open.
struct Browser<'a> {
    own: &'a Mine,
    list: List,
    /// 翻開的是第幾個範例（`EXAMPLES` 的順序）；None = 在清單。/ Which example is open (its place in `EXAMPLES`); None = the list.
    open: Option<usize>,
    /// 那一頁往下捲了幾行。/ How far down that page is scrolled.
    scroll: usize,
    /// 上次畫的高度（Home / End 用）。/ The height drawn last (for Home / End).
    lines: usize,
}

/// 主題的標題，放在它第一個範例前面。/ Each topic's title, before its first example.
fn headings() -> Vec<(usize, String)> {
    TOPICS.iter().filter_map(|t| Some((EXAMPLES.iter().position(|e| e.topic == t.id)?, lang::get(t.title).to_string()))).collect()
}

fn list(own: &Mine) -> List {
    let topic = |ex: &Example| TOPICS.iter().find(|t| t.id == ex.topic).map_or("", |t| lang::get(t.title));
    let row = |ex: &Example| Row {
        name: lang::get(ex.title).to_string(),
        cells: vec![Cell { text: ex.lines.first().map(|l| own.fill(l)).unwrap_or_default(), style: color::DIM, right: false }],
        words: ex.lines.iter().chain([&ex.title, &ex.note, &lang::get(ex.note), &topic(ex), &ex.topic]).map(|t| t.to_string()).collect(),
        enabled: true,
        ..Row::default()
    };
    let words = Words { title: ts!("What do you want to do?").into(), hint: ts!("type a word: port, copy, vpn…"), enter: ts!("show it"), noun: noun::EXAMPLE, none_enabled: "" };
    List::new(words, EXAMPLES.iter().map(row).collect()).headed(headings())
}

impl Browser<'_> {
    /// 同一個主題裡的上一個或下一個；到頭了就不動。/ The one before or after in the same topic; unchanged at either end.
    fn turn(&mut self, at: usize, forward: bool) {
        let Some(ex) = EXAMPLES.get(at) else { return };
        let same = |i: &usize| EXAMPLES.get(*i).is_some_and(|e| e.topic == ex.topic);
        let next = if forward { at.checked_add(1).filter(same) } else { at.checked_sub(1).filter(same) };
        if let Some(next) = next {
            self.open = Some(next);
            self.scroll = 0;
        }
    }
}

impl Screen for Browser<'_> {
    /// 要印出來的那個範例（`EXAMPLES` 的順序）；None = 不做了。/ The example to print (its place in `EXAMPLES`); None = left without one.
    type Out = Option<usize>;

    fn typed_before(&mut self, text: &str) {
        self.list.typed_ahead(text);
    }

    fn draw(&mut self, cols: usize, lines: usize, look: Look) -> Frame {
        self.lines = lines;
        match self.open.and_then(|at| EXAMPLES.get(at)) {
            Some(ex) => page::frame(ex, self.own, &mut self.scroll, cols, lines, look),
            None => self.list.draw(cols, lines, look),
        }
    }

    fn key(&mut self, key: Key) -> Option<Self::Out> {
        let Some(at) = self.open else {
            return match self.list.press(key) {
                Step::Stay => None,
                Step::Picked(at) => {
                    self.open = Some(at);
                    self.scroll = 0;
                    None
                }
                _ => Some(None),
            };
        };
        match key {
            Key::Enter => return Some(Some(at)),
            Key::Cancel => return Some(None),
            // 回清單：反白停在剛看的那一個。/ Back to the list, with the highlight on the one just looked at.
            Key::Back | Key::Backspace => {
                self.list.point_at(at);
                self.open = None;
            }
            Key::PageDown => self.turn(at, true),
            Key::PageUp => self.turn(at, false),
            Key::Down => self.scroll = self.scroll.saturating_add(1),
            Key::Up => self.scroll = self.scroll.saturating_sub(1),
            Key::Home => self.scroll = 0,
            // 捲到底：畫的時候會收回到最後一頁。/ To the end: drawing pulls it back to the last page.
            Key::End => self.scroll = usize::MAX,
            Key::Char(' ') => self.scroll = self.scroll.saturating_add(self.lines.saturating_sub(4).max(1)),
            Key::Char(_) | Key::Complete | Key::Clear | Key::All => {}
        }
        None
    }
}

/// 讓人選一個範例來看；回傳按了 Enter 要印出來的那一個。取消 = [`pick::Cancelled`]。
/// Let the person look through the examples; returns the one Enter asked to print. Cancelling = [`pick::Cancelled`].
pub(super) fn browse(own: &Mine) -> Result<&'static Example> {
    let mut browser = Browser { own, list: list(own), open: None, scroll: 0, lines: 24 };
    let picked = pick::run(&mut browser)?;
    picked.and_then(|at| EXAMPLES.get(at)).ok_or_else(|| pick::Cancelled.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mascot::Paint;

    /// 清單 ↔ 一頁：Enter 翻開，左右在同一個主題裡換（到頭就停），Esc 回清單而且反白停在剛看的那一個，那一頁的 Enter 是
    /// 「印出來」，Ctrl+C 與清單的 Esc 是不做了。
    /// The list ↔ a page: Enter opens, left and right move within the topic (and stop at its ends), Esc goes back to the
    /// list with the highlight on the one just looked at, Enter on the page means "print it", and Ctrl+C, or Esc on the
    /// list, leaves without one.
    #[test]
    fn keys_go_from_the_list_to_a_page_and_back() {
        let own = Mine::of(&crate::complete::Known::default());
        let look = Look { paint: Paint::Mono, basic: false };
        let mut b = Browser { own: &own, list: list(&own), open: None, scroll: 0, lines: 24 };
        let screen = |b: &mut Browser| b.draw(100, 30, look).lines.join("\n");
        let first = screen(&mut b);
        let titles: Vec<&str> = TOPICS.iter().map(|t| t.title).collect();
        assert!(first.contains("What do you want to do?") && first.contains(titles[0]) && first.contains(titles[1]), "the list is grouped by topic: {first}");
        let everyday = EXAMPLES.iter().filter(|e| e.topic == TOPICS[0].id).count();
        let steps: &[(Key, Option<Option<usize>>, Option<usize>)] = &[
            (Key::Enter, None, Some(0)),
            (Key::PageUp, None, Some(0)),
            (Key::PageDown, None, Some(1)),
            (Key::PageDown, None, Some(2)),
            (Key::Char('x'), None, Some(2)),
            (Key::Back, None, None),
        ];
        for (key, out, open) in steps {
            assert_eq!((b.key(*key), b.open), (*out, *open), "{key:?}");
        }
        let back = screen(&mut b);
        let here = back.lines().find(|l| l.trim_start().starts_with(crate::pick::POINTER)).unwrap_or_default();
        assert!(here.contains(EXAMPLES[2].title), "back on the list, the one just looked at is highlighted: {back}");
        // 到主題的最後一個就不再往後。/ At a topic's last example it goes no further.
        b.open = Some(everyday - 1);
        assert_eq!((b.key(Key::PageDown), b.open), (None, Some(everyday - 1)));
        assert_eq!(b.key(Key::Enter), Some(Some(everyday - 1)), "Enter on a page: print this one");
        assert_eq!(b.key(Key::Cancel), Some(None), "Ctrl+C on a page");
        b.open = None;
        // 打字是搜尋；選到的是對得上的那一個，不是第幾列。/ Typing searches; what is picked is the example that matched, not a row number.
        "socks".chars().for_each(|c| assert_eq!(b.key(Key::Char(c)), None));
        assert_eq!(b.key(Key::Enter), None);
        assert_eq!(b.open.and_then(|at| EXAMPLES.get(at)).map(|e| e.id), Some("forwardSocks"));
        assert!(screen(&mut b).contains("SOCKS"));
        b.open = None;
        assert_eq!(b.key(Key::Back), Some(None), "Esc on the list");
    }
}
