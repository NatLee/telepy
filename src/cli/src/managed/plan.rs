//! 規劃：想寫的裝置哪些寫得進去、哪些舊主機要走（`plan`）。
//! The plan: which wanted devices can be written and which older hosts go (`plan`).

use super::*;

/// 想寫進新檔的一個裝置。/ A device wanted in the new file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub alias: String,
    pub tunnel: i64,
    pub user: Option<String>,
}

/// 舊主機怎麼辦。/ What to do with older hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Older {
    Replace,
    Delete,
    Keep,
}

/// 一個想要的裝置為什麼沒寫。/ Why a wanted device wasn't written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// 名字是其他的（手寫、別台伺服器、別人的檔）。/ The name is an other's.
    Taken,
    /// 名字被留著的舊主機佔住。/ The name is held by an older host that stays.
    Older,
    /// 另一條通道也要這個名字，而它拿到了。/ Another tunnel wants the name too and got it.
    Clash(usize),
}

/// 規劃的結果：每個想要的裝置寫不寫（`None` = 寫），要拿掉哪些舊主機（`hosts` 的索引）。
/// The plan: for each wanted device whether it is written (`None` = written), and which older hosts go (indices
/// into `hosts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub skip: Vec<Option<Skip>>,
    pub remove: Vec<usize>,
}

fn same(h: &Host, w: &Want) -> bool {
    matches!(&h.role, Role::Device { tunnel, user: Some(u) } if *tunnel == w.tunnel && w.user.as_deref().map(unquote).as_deref() == Some(u.as_str()))
}

/// 規劃（規則見 `mod.rs` 的模型）。`ours` = 新檔是哪個檔：它整份重寫，只拿來決定同名時誰優先。
/// Plan it (the rules: the model in `mod.rs`). `ours` = which file the new one is: rewritten whole, it only decides who keeps a name.
pub fn plan(hosts: &[Host], ours: usize, wants: &[Want], policy: Older) -> Plan {
    let older: Vec<usize> = hosts.iter().enumerate().filter(|(_, h)| h.file != ours && matches!(h.role, Role::Device { .. })).map(|(i, _)| i).collect();
    let others: Vec<&str> = hosts.iter().filter(|h| h.file != ours && !matches!(h.role, Role::Device { .. })).map(|h| h.alias.as_str()).collect();
    // 原本持有名字的：新檔裡的，以及別的檔裡 S 的舊主機。/ Who held a name before: the new file's hosts, and S's
    // older hosts in other files.
    let previous: Vec<&Host> = hosts.iter().filter(|h| h.file == ours || matches!(h.role, Role::Device { .. })).collect();
    let mut remove: Vec<usize> = match policy {
        Older::Keep => Vec::new(),
        Older::Delete => older.clone(),
        Older::Replace => older.iter().copied().filter(|i| hosts.get(*i).is_some_and(|h| wants.iter().any(|w| same(h, w)))).collect(),
    };
    loop {
        let mut skip: Vec<Option<Skip>> = vec![None; wants.len()];
        let mut owner: Vec<(&str, usize)> = Vec::new();
        for (i, w) in wants.iter().enumerate() {
            let held_by_older = older.iter().any(|o| !remove.contains(o) && hosts.get(*o).is_some_and(|h| h.alias == w.alias));
            let reason = if others.contains(&w.alias.as_str()) {
                Some(Skip::Taken)
            } else if held_by_older {
                Some(Skip::Older)
            } else {
                None
            };
            if let Some(r) = reason {
                if let Some(slot) = skip.get_mut(i) {
                    *slot = Some(r);
                }
                continue;
            }
            // 名字的主人：先看留在別的檔、佔著這個名字的 S 舊主機（只有它的身分能取代它），再看新檔原本的。
            // Who owns the name: first an older S host holding it in another file (only its identity can replace it),
            // then the new file's.
            let held_by = |h: &&Host| h.alias == w.alias && h.file != ours && matches!(h.role, Role::Device { .. });
            let older_holds = previous.iter().any(held_by);
            let had = if older_holds { previous.iter().any(|h| held_by(h) && same(h, w)) } else { previous.iter().any(|h| h.alias == w.alias && same(h, w)) };
            match owner.iter_mut().find(|(a, _)| *a == w.alias) {
                None => owner.push((&w.alias, i)),
                Some(slot) if had => {
                    let lost = slot.1;
                    slot.1 = i;
                    if let Some(s) = skip.get_mut(lost) {
                        *s = Some(Skip::Clash(i));
                    }
                }
                Some(slot) => {
                    let won = slot.1;
                    if let Some(s) = skip.get_mut(i) {
                        *s = Some(Skip::Clash(won));
                    }
                }
            }
        }
        if policy != Older::Replace {
            return Plan { skip, remove };
        }
        // 換掉的舊主機，它的身分要真的寫進去了；沒寫進去的就留著，再算一次。/ A replaced older host's identity must
        // really be written; one that isn't stays, and it is worked out again.
        let keep: Vec<usize> = remove
            .iter()
            .copied()
            .filter(|i| hosts.get(*i).is_some_and(|h| wants.iter().zip(&skip).any(|(w, s)| s.is_none() && same(h, w))))
            .collect();
        if keep.len() == remove.len() {
            return Plan { skip, remove };
        }
        remove = keep;
    }
}
