//! 拿 refresh token 換下一把的規則（純函式；`db::oauth::grant_renew` 在一個寫入交易裡照著做）。
//!
//! 每換一次就給一把新的，舊的用完了（輪替）；用完的之後再出現，就是有人拿著抄走的。可是回應會在路上不見：伺服器這邊換了，客戶端手上還是舊的。所以舊的要等
//! 看得出新的到了才算用完：拿新的 access token 用過，或拿新的 refresh token 來換過（`db::oauth::renewal_arrived`）。在那之前拿舊的再來問：
//! - 寬限之內 = 重送，或同一個客戶端的兩個行程同時換：給同一把。所以第一次給的是推出來的，不是亂數。
//! - 過了寬限 = 那個回應丟了：裡面的兩把都作廢，給另一把。這一把是亂數，之後每問一次就再給另一把、前一把作廢：抄走舊的那一把、一直拿它來問的人，沒辦法跟本人
//!   共用同一個登入而不被發現。作廢的 refresh token 有人拿出來用，就是外流。
//!
//! The rules for exchanging a refresh token for the next one (pure; `db::oauth::grant_renew` carries them out in one write transaction).
//!
//! Every exchange gives a new token and uses up the old one (rotation); one that is used up and turns up later means that somebody holds a copy. But an answer can be lost on
//! the way: the server has moved on, and all the client holds is the old one. So the old one is only used up once something shows that the new one arrived: its access token
//! was used, or its refresh token was renewed with (`db::oauth::renewal_arrived`). Asked with the old one before that:
//! - within the grace it is a retry, or two processes of one client renewing at once: the same token again. That is why the first one given is derived, not random.
//! - after the grace that answer was lost: both tokens in it are void and another one is given. That one is random, so each further question gives yet another and voids the
//!   one before: whoever copied the old token and keeps asking with it can't share the sign-in with its owner unnoticed. A void refresh token that is brought out is a leak.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use super::{hash_token, past_the_grace, random_token, REFRESH_TOKEN_PREFIX};

/// 一個登入收哪些 refresh token（都是雜湊）。/ Which refresh tokens a sign-in takes (hashes, all of them).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Held {
    /// 目前的那一把。/ The current one.
    pub current: Option<String>,
    /// 目前這一把換掉的那一把，還看不出目前這一把到了沒有的時候；看得出來了就沒有。/ The one it replaced, while nothing shows that the current one arrived; none once something does.
    pub before: Option<String>,
    /// `before` 上一次是什麼時候來換的。/ When `before` was last exchanged.
    pub exchanged_at: Option<String>,
}

/// 這一次是怎麼給的。/ How a token came to be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// 拿目前那一把來換。/ Asked with the current one.
    First,
    /// 剛剛才換過，同一個回應再給一次：什麼都不必寫。/ Exchanged only just, and the same answer once more: nothing to write.
    Again,
    /// 先前那個回應當作丟了：裡面的作廢，給另一把。/ The answer before counts as lost: what was in it is void, and this is another one.
    AfterLoss,
}

/// 拿 `presented` 來換，給哪一把；`None` = 不收它。/ The token given for `presented`; `None` = it isn't taken.
pub fn answer(secret_key: &str, grant_id: i64, presented: &str, held: &Held, now: &str) -> Option<(String, How)> {
    let hash = Some(hash_token(presented));
    if held.current == hash {
        return Some((derived(secret_key, grant_id, now, presented), How::First));
    }
    if held.before != hash {
        return None;
    }
    let just_now = held.exchanged_at.as_deref().filter(|at| !past_the_grace(at, now));
    let first_given = just_now.map(|at| derived(secret_key, grant_id, at, presented)).filter(|token| held.current == Some(hash_token(token)));
    Some(first_given.map_or_else(|| (random_token(REFRESH_TOKEN_PREFIX), How::AfterLoss), |token| (token, How::Again)))
}

/// 這一次換發給的：從哪個登入、什麼時候、換掉哪一把推出來，所以每次都一樣；沒有伺服器的金鑰就推不出來。
/// What one exchange gives: derived from the sign-in, the time and the token it replaces, so it is the same every time, and nobody works it out without the server's key.
fn derived(secret_key: &str, grant_id: i64, at: &str, replaced: &str) -> String {
    let key = Sha256::digest(format!("telepy-oauth-renewal-v1:{secret_key}").as_bytes());
    let mut mac: Hmac<Sha256> = crate::util::hmac(&key);
    mac.update(format!("{grant_id}:{at}:{replaced}").as_bytes());
    format!("{REFRESH_TOKEN_PREFIX}{}", URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-12-31 10:00:00.000000";
    const SOON: &str = "2026-12-31 10:00:30.000000";
    const LATER: &str = "2026-12-31 10:00:31.000000";

    fn ask(presented: &str, held: &Held, now: &str) -> Option<(String, How)> {
        answer("key", 7, presented, held, now)
    }

    /// 換過一次之後的樣子：目前是 `given`，換掉的是 `old`。/ What is held after one exchange: `given` is current, `old` is what it replaced.
    fn after(given: &str, old: &str, at: &str) -> Held {
        Held { current: Some(hash_token(given)), before: Some(hash_token(old)), exchanged_at: Some(at.into()) }
    }

    #[test]
    fn the_same_answer_again_at_once_and_another_one_after_a_loss() {
        let fresh = Held { current: Some(hash_token("tpr_old")), before: None, exchanged_at: None };
        let (given, how) = ask("tpr_old", &fresh, AT).unwrap();
        assert_eq!((how, given.len()), (How::First, random_token(REFRESH_TOKEN_PREFIX).len()));

        let held = after(&given, "tpr_old", AT);
        assert_eq!(ask("tpr_old", &held, SOON), Some((given.clone(), How::Again)));
        let (another, how) = ask("tpr_old", &held, LATER).unwrap();
        assert_eq!(how, How::AfterLoss);
        assert_ne!(another, given);

        // 丟過之後給的，馬上再問也不是同一把。/ What is given after a loss isn't given again, even at once.
        let (yet_another, how) = ask("tpr_old", &after(&another, "tpr_old", LATER), LATER).unwrap();
        assert_eq!(how, How::AfterLoss);
        assert_ne!(yet_another, another);
    }

    #[test]
    fn nothing_but_the_current_one_and_the_one_it_replaced_is_taken() {
        let arrived = Held { before: None, ..after("tpr_new", "tpr_old", AT) };
        assert_eq!(ask("tpr_old", &arrived, AT), None);
        assert_eq!(ask("tpr_older", &after("tpr_new", "tpr_old", AT), AT), None);
        assert_eq!(ask("tpr_new", &Held { current: None, before: None, exchanged_at: None }, AT), None, "signed out");
    }

    #[test]
    fn an_exchange_is_derived_from_all_that_makes_it_that_exchange() {
        let given = derived("key", 7, AT, "tpr_old");
        assert_eq!(derived("key", 7, AT, "tpr_old"), given);
        for other in [derived("another key", 7, AT, "tpr_old"), derived("key", 8, AT, "tpr_old"), derived("key", 7, SOON, "tpr_old"), derived("key", 7, AT, "tpr_older")] {
            assert_ne!(other, given);
        }
    }
}
