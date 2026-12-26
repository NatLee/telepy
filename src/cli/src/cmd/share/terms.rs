//! 指令（或設定頁）說了要給什麼：權限、哪幾個帳號、到什麼時候，各自可以沒說。接在原本有的上面就是之後的樣子；送給伺服器
//! 的只有說了的那幾樣。純函式。
//! What the command (or its page) says is given: the permission, which accounts, until when, each of which may be left
//! unsaid. Put over what there is, it is how things will be; only what was said is sent. Pure.

use super::access::{self, Access};
use super::until::{self, End};
use super::*;
use crate::cli_def::Permission;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Terms {
    pub permission: Option<Permission>,
    /// 整份換成這幾個；空的 = 一個都沒有。/ These replace the whole list; empty = none at all.
    pub accounts: Option<Vec<(i64, String)>>,
    pub until: Option<End>,
}

impl Terms {
    /// `registered` = 這條通道登記的帳號，`now` = 這個指令的現在（`--for` 從這裡算）。/ `registered` = the accounts registered on the tunnel, `now` = the moment of this command (`--for` counts from it).
    pub fn of(a: &AccessArgs, registered: &[(i64, String)], tunnel: &str, now: i64) -> Result<Terms> {
        let account = |name: &String| registered.iter().find(|(_, n)| n == name).cloned().ok_or_else(|| anyhow!(no_account(tunnel, name, registered)));
        let mut accounts: Vec<(i64, String)> = Vec::new();
        for name in &a.account {
            let found = account(name)?;
            if !accounts.contains(&found) {
                accounts.push(found);
            }
        }
        let said = !accounts.is_empty() || a.no_accounts;
        let until = a.for_.map(|length| End::At(now.saturating_add(length))).or(a.until);
        Ok(Terms { permission: a.permission, accounts: said.then_some(accounts), until })
    }

    /// 第一次分享：沒說的照預設。/ A first share: what isn't said is the default.
    pub fn first(self) -> Terms {
        Terms { permission: self.permission.or(Some(Permission::View)), accounts: self.accounts.or(Some(Vec::new())), until: self.until.or(Some(End::Never)) }
    }

    /// 接在原本有的上面，變成什麼。留著的暫時帳號照原本的期限；說了權限，暫時提高的就結束。
    /// Put over what they have: how it will be. A temporary account that stays keeps its end; a permission that is said ends one raised for a while.
    pub fn over(&self, had: &Access) -> Access {
        let ends = |name: &str| had.accounts.iter().find(|(n, _)| n == name).and_then(|(_, until)| until.clone());
        Access {
            permission: self.permission.unwrap_or(had.permission),
            accounts: self.accounts.as_ref().map_or_else(|| had.accounts.clone(), |all| all.iter().map(|(_, name)| (name.clone(), ends(name))).collect()),
            until: match self.until {
                None => had.until.clone(),
                Some(End::Never) => None,
                Some(End::At(at)) => Some(until::iso(at)),
            },
            raised: if self.permission.is_some() { None } else { had.raised.clone() },
        }
    }

    /// 說了的那幾樣，照伺服器的欄位。/ What was said, in the server's fields.
    pub fn body(&self) -> serde_json::Map<String, Value> {
        let permission = self.permission.map(|p| ("permission_type", json!(access::word(p))));
        let accounts = self.accounts.as_ref().map(|all| ("allowed_target_username_ids", json!(all.iter().map(|(id, _)| id).collect::<Vec<_>>())));
        let until = self.until.map(|end| ("expires_at", if let End::At(at) = end { json!(until::iso(at)) } else { Value::Null }));
        permission.into_iter().chain(accounts).chain(until).map(|(key, v)| (key.to_string(), v)).collect()
    }
}

/// 通道沒有這個帳號：說像哪一個，和有哪些。/ The tunnel has no such account: which one it looks like, and what there is.
fn no_account(tunnel: &str, name: &str, registered: &[(i64, String)]) -> String {
    let names: Vec<&str> = registered.iter().map(|(_, n)| n.as_str()).collect();
    let what = tr!("{tunnel} has no account called '{name}'.");
    if names.is_empty() {
        return format!("{what} {}", ts!("None is registered on it yet: that is done in the web app."));
    }
    let near = target::alike(name, &names).first().map(|last| format!(" {}", tr!("Did you mean {last}?"))).unwrap_or_default();
    format!("{what}{near}\n  {}", tr!("It has: {}", names.join(ts!(", "))))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_000_000;

    fn registered() -> Vec<(i64, String)> {
        vec![(11, "pi".into()), (12, "root".into())]
    }

    fn said(flags: &str) -> Terms {
        let line = format!("share edit nas alice {flags}");
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        let Ok(Cmd::Share(ShareArgs { action: Some(ShareAction::Edit(a)), .. })) = crate::cli_def::again(&words) else { panic!("{line}") };
        Terms::of(&a.access, &registered(), "nas", NOW).unwrap_or_else(|e| panic!("{flags}: {e}"))
    }

    /// 說了什麼就送什麼；第一次分享時，沒說的照預設補齊。/ What is said is what is sent; for a first share the defaults fill in the rest.
    #[test]
    fn only_what_is_said_is_sent() {
        let (hour, day) = (until::iso(NOW + 3600), "2126-12-31T18:00:00Z");
        for (flags, sent, first) in [
            ("", json!({}), json!({ "permission_type": "view", "allowed_target_username_ids": [], "expires_at": null })),
            ("--account pi --account pi", json!({ "allowed_target_username_ids": [11] }), json!({ "permission_type": "view", "allowed_target_username_ids": [11], "expires_at": null })),
            ("--no-accounts --until never", json!({ "allowed_target_username_ids": [], "expires_at": null }), json!({ "permission_type": "view", "allowed_target_username_ids": [], "expires_at": null })),
            ("--permission edit --account root --account pi --for 1h", json!({ "permission_type": "edit", "allowed_target_username_ids": [12, 11], "expires_at": hour }), json!({ "permission_type": "edit", "allowed_target_username_ids": [12, 11], "expires_at": hour })),
            // 「管理」是每一個帳號；改成它時，旁邊存著的名單不動。/ ADMIN is every account; changing to it leaves the list kept beside it alone.
            ("--permission admin", json!({ "permission_type": "admin" }), json!({ "permission_type": "admin", "allowed_target_username_ids": [], "expires_at": null })),
            (&format!("--until {day}"), json!({ "expires_at": day }), json!({ "permission_type": "view", "allowed_target_username_ids": [], "expires_at": day })),
        ] {
            assert_eq!(Value::Object(said(flags).body()), sent, "{flags}");
            assert_eq!(Value::Object(said(flags).first().body()), first, "{flags}, a first share");
        }
    }

    /// 之後的樣子：沒說的照舊，暫時的帳號留著就照原本的期限，說了權限就不再是暫時的。
    /// How it will be: what isn't said stays, a temporary account that is kept keeps its end, a permission that is said is no longer for a while.
    #[test]
    fn it_goes_over_what_they_have() {
        let soon = Some("2026-12-25T10:40:00Z".to_string());
        let had = Access { permission: Permission::Admin, accounts: vec![("pi".into(), None), ("root".into(), soon.clone())], until: Some("2027-01-01T00:00:00Z".into()), raised: Some(("2026-12-25T12:00:00Z".into(), Permission::View)) };
        for (flags, want) in [
            ("", had.clone()),
            ("--until never", Access { until: None, ..had.clone() }),
            ("--for 1h", Access { until: Some(until::iso(NOW + 3600)), ..had.clone() }),
            ("--account root", Access { accounts: vec![("root".into(), soon.clone())], ..had.clone() }),
            ("--no-accounts", Access { accounts: vec![], ..had.clone() }),
            ("--permission view --account root --account pi", Access { permission: Permission::View, accounts: vec![("root".into(), soon), ("pi".into(), None)], raised: None, ..had.clone() }),
        ] {
            assert_eq!(said(flags).over(&had), want, "{flags}");
        }
    }

    #[test]
    fn an_account_the_tunnel_does_not_have_is_named() {
        let _said = crate::lang::Speaking::now(crate::lang::Lang::En);
        for (typed, has, says) in [
            ("rot", registered(), "nas has no account called 'rot'. Did you mean root?\n  It has: pi, root"),
            ("Pi", registered(), "nas has no account called 'Pi'. Did you mean pi?\n  It has: pi, root"),
            ("postgres", registered(), "nas has no account called 'postgres'.\n  It has: pi, root"),
            ("pi", vec![], "nas has no account called 'pi'. None is registered on it yet: that is done in the web app."),
        ] {
            let a = AccessArgs { account: vec![typed.into()], ..Default::default() };
            assert_eq!(Terms::of(&a, &has, "nas", NOW).unwrap_err().to_string(), says);
        }
    }
}
