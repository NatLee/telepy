//! 伺服器給的值（`online`、`owner`、`manual`）給人看的說法。英文就是那個值本身，跟以前一樣；程式要判斷、上色都看值，不看這裡回的字。
//! 同一個英文字在別處是別的意思時（`never` 也是「永不過期」、`user` 也是「使用者」），這裡用另一句當翻譯的鍵。
//! What the server's values (`online`, `owner`, `manual`) are called for people. In English the value itself, as before;
//! code that decides or colours looks at the value, never at what this returns. Where the same English word means
//! something else elsewhere (`never` is also "never expires", `user` also a person), another sentence is the key here.

use super::{current, Lang};

type Words = fn(&str) -> Option<&'static str>;

fn said(word: &str, words: Words) -> &str {
    if current() == Lang::En { word } else { words(word).unwrap_or(word) }
}

/// 通道的狀態。/ A tunnel's state.
pub fn health(word: &str) -> &str {
    said(word, |w| {
        Some(match w {
            "online" => ts!("online"),
            "degraded" => ts!("degraded"),
            "offline" => ts!("offline"),
            "removed" => ts!("removed"),
            "never" => ts!("never connected"),
            _ => return None,
        })
    })
}

/// 你對通道的權限。/ What you may do with a tunnel.
pub fn permission(word: &str) -> &str {
    said(word, |w| {
        Some(match w {
            "owner" => ts!("owner"),
            "admin" => ts!("may manage it"),
            "edit" => ts!("may edit it"),
            "view" => ts!("may view it"),
            _ => return None,
        })
    })
}

/// 分享給人的權限，跟網頁用一樣的字。/ The permission given with a share, in the web's words.
pub fn level(word: &'static str) -> &'static str {
    match (current(), word) {
        (Lang::En, _) => word,
        (_, "view") => ts!("View"),
        (_, "edit") => ts!("Edit"),
        (_, "admin") => ts!("Admin"),
        _ => word,
    }
}

/// 區網主機是怎麼來的。/ Where a LAN host came from.
pub fn source(word: &str) -> &str {
    said(word, |w| {
        Some(match w {
            "manual" => ts!("added by hand"),
            "scan" => ts!("found by a scan"),
            "self" => ts!("the device itself"),
            _ => return None,
        })
    })
}

/// 登入區網主機用的是什麼。/ What a login to a LAN host used.
pub fn lan_login(word: &str) -> &str {
    said(word, |w| {
        Some(match w {
            "Telepy's key" => ts!("Telepy's key"),
            "a password" => ts!("a password"),
            _ => return None,
        })
    })
}

/// 加入指令走到哪一步。/ How far a join command is.
pub fn join_phase(word: &str) -> &str {
    said(word, |w| {
        Some(match w {
            "waiting" => ts!("waiting for the device"),
            "registered" => ts!("the tunnel is there, the device not yet"),
            "connected" => ts!("the device is connected, Telepy tries to log in"),
            "verified" => ts!("done: Telepy logged in through the tunnel"),
            "failed" => ts!("failed"),
            _ => return None,
        })
    })
}

/// 片段是誰的。/ Whose a snippet is.
pub fn snippet(word: &str) -> &str {
    said(word, |w| {
        Some(match w {
            "user" => ts!("mine"),
            "tunnel" => ts!("this device"),
            "site" => ts!("everyone's"),
            _ => return None,
        })
    })
}

/// API token 的狀態。/ An API token's state.
pub fn token(word: &str) -> &str {
    said(word, |w| {
        Some(match w {
            "active" => ts!("active"),
            "expired" => ts!("expired"),
            "revoked" => ts!("revoked"),
            _ => return None,
        })
    })
}
