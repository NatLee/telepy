//! 身分提供者當公司目錄用時，SCIM 同步和登入時的群組共用的：一再要求、一再被拒絕的只說一次，和跟著一個角色或群組走的那些。
//! What SCIM and a sign-in's groups share when a provider acts as the company's directory: what it asks for and is refused again
//! and again is told once, and what goes with a role or a group.

use std::collections::HashSet;
use std::fmt::Display;
use std::sync::{Mutex, MutexGuard};

use crate::db;
use crate::state::AppState;
use crate::util::{plural, quoted};

/// 公司目錄說的（推來的請求、經由它的登入）一次做一件，從看現在是什麼樣子到最後一個寫入（`scim::api::changing`、`api::oidc::sign_in`）。
/// 全站一把，不分提供者與人：最後一位管理員、同名的帳號這些規則跨著人與提供者。輪到的時候做的只有本機資料庫的事，不等網路：
/// 一個帳號約 1 毫秒、200 人的群組約 10 毫秒（2026-12-30 量的），所以排在一整批同步後面的登入，一次只等幾毫秒。
/// What a company directory says (a request it sends, a sign-in through it) is carried out one at a time, from the first look at how
/// things are to the last write (`scim::api::changing`, `api::oidc::sign_in`). One for the whole site, whoever the provider and the
/// person: the last administrator and two accounts of one name are rules across people and providers. A turn only does work in the
/// local database and waits for no network: about 1 ms for an account and 10 ms for a group of 200 (measured 2026-12-30), so
/// a sign-in behind a whole sync waits milliseconds at a time.
#[derive(Debug, Default)]
pub struct Turns {
    one: tokio::sync::Mutex<()>,
    waiting: std::sync::atomic::AtomicUsize,
}

impl Turns {
    /// 等到輪到自己；拿著回傳的東西直到做完。/ Waits for its turn, which lasts for as long as what this returns is held.
    pub async fn take(&self) -> tokio::sync::MutexGuard<'_, ()> {
        struct Waiting<'a>(&'a std::sync::atomic::AtomicUsize);
        impl Drop for Waiting<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        self.waiting.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _waiting = Waiting(&self.waiting);
        self.one.lock().await
    }

    /// 現在有幾個在排隊。測試靠它知道「另一個真的在等了」，不是睡一下再猜。/ How many are waiting now. Tests learn from it that
    /// the other one really waits, where a sleep would only guess.
    pub fn waiting(&self) -> usize {
        self.waiting.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// 目錄要的、Telepy 可能不照做的：網站要留得住一位管理員。/ What a directory wants and Telepy may not do: the site keeps an administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wish {
    SwitchOff,
    TakeAdminRole,
}

/// 哪些拒絕已經說過了（這樣要求的, 提供者, 對誰）。目錄每隔幾分鐘就把同樣的再要求一次，日誌不該每隔幾分鐘就多一行。只在記憶體：
/// 重新啟動之後再說一次。
/// Which refusals were told already: (the wish, the provider, about whom). A directory asks for the same thing every few minutes,
/// and the log shouldn't grow a line each time. Kept in memory only: after a restart it is told once more.
#[derive(Debug, Default)]
pub struct Refusals(Mutex<HashSet<(Wish, i64, i64)>>);

impl Refusals {
    fn told(&self) -> MutexGuard<'_, HashSet<(Wish, i64, i64)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 每次決定都要問，照做了的也是：這一次被拒絕、而且還沒說過，才是 `true`。照做了、或不再要求了，就忘掉，下一次又是第一次。
    /// Asked at every decision, one that was carried out included: `true` when this one was refused and that was not told yet. Once
    /// it is carried out, or no longer asked for, it is forgotten, and the next time is a first one again.
    pub fn first(&self, wish: Wish, provider: i64, person: i64, refused: bool) -> bool {
        let this = (wish, provider, person);
        let mut told = self.told();
        if refused {
            return told.insert(this);
        }
        told.remove(&this);
        false
    }
}

/// 一個角色或群組剛刪掉：指向它的單一登入規則、誰從規則得到過它，和同步的對應，都跟著它走。規則是管理員設的，所以少了幾條要說一聲，寫在
/// 刪掉它的那一行後面、同一種事件（`kind`）。
/// A role or a group was just deleted: the sign-in rules pointing at it, the record of whom they gave it to, and the sync's own
/// mapping go with it. Administrators made those rules, so how many went is told, in the line after its deletion and of the same `kind`.
pub async fn went_with_it(state: &AppState, kind: &str, by: impl Display, noun: &str, (id, name): (i64, &str)) -> sqlx::Result<()> {
    if let Some(line) = rules_ended(db::oidc::forget_group(&state.db, id).await?, by, noun, name) {
        state.gateway.event(kind, None, None, None, line).await;
    }
    Ok(())
}

/// 那一行：幾條登入規則跟著走了（沒有 = 不說）。/ That line: how many sign-in rules went with it (none = nothing to tell).
pub fn rules_ended(rules: usize, by: impl Display, noun: &str, name: &str) -> Option<String> {
    (rules > 0).then(|| format!("{} for the {noun} {} ended: {by} deleted the {noun}", plural(rules, "sign-in rule", "sign-in rules"), quoted(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_told_once_until_it_goes_another_way() {
        use Wish::{SwitchOff, TakeAdminRole};
        let refusals = Refusals::default();
        // (要什麼, 哪個提供者, 對誰, 這次拒絕了沒, 要不要說)。/ (what is wanted, the provider, about whom, refused this time, told).
        let decided = [
            (SwitchOff, 1, 7, false, false),
            (SwitchOff, 1, 7, true, true),
            (SwitchOff, 1, 7, true, false),
            // 別的要求、別的提供者、別人，各算各的。/ Another wish, another provider and another person each count by themselves.
            (TakeAdminRole, 1, 7, true, true),
            (SwitchOff, 2, 7, true, true),
            (SwitchOff, 1, 8, true, true),
            (SwitchOff, 1, 7, false, false),
            (SwitchOff, 1, 7, true, true),
            (TakeAdminRole, 1, 7, true, false),
            (SwitchOff, 1, 8, true, false),
        ];
        for (n, (wish, provider, person, refused, told)) in decided.into_iter().enumerate() {
            assert_eq!(refusals.first(wish, provider, person, refused), told, "decision {}: {wish:?}, provider {provider}, person {person}", n + 1);
        }
    }
}
