//! 「這台電腦的 ssh 進得去這台裝置嗎？」：照真正的路徑一關一關看——gateway 認不認得它送的金鑰（登記過、沒到期、
//! 「個人 SSH 金鑰」功能開著）、這個人能不能連這台裝置、這個帳號允不允許、要不要先在網頁確認身分（step-up）、
//! 裝置在不在線上、裝置那個帳號的 authorized_keys 有沒有那把金鑰。`telepy ssh / scp / sftp` 在交給 OpenSSH 之前問一次
//! （`POST /api/reverse/server/{id}/ssh-check`），被擋的時候就能說清楚為什麼、怎麼修，不是只剩一句
//! `Permission denied (publickey)`。這裡全是純函式；資料由 `api::device_keys::ssh_check` 準備。
//! "Will this computer's ssh get into this device?", checked hop by hop along the real path: does the gateway know a
//! key it offers (registered, unexpired, personal keys turned on), may this person reach the device, is the account
//! allowed, is a step-up confirmation needed, is the device online, and does that account's authorized_keys hold the
//! key. `telepy ssh / scp / sftp` asks once before handing over to OpenSSH, so a refusal comes with the reason and the
//! fix instead of a bare `Permission denied (publickey)`. Pure functions; `api::device_keys::ssh_check` gathers the data.

use serde::Serialize;

/// 一次最多檢查幾把（ssh 預設會送的檔案 + agent 裡的，很少超過十把）。/ At most this many offered keys per check.
pub const MAX_OFFERED: usize = 32;

/// gateway 那一關。/ The gateway hop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewayState {
    /// 至少一把送出的金鑰是這個人登記過、沒到期的。/ At least one offered key is this person's and unexpired.
    Ok,
    /// 送出的金鑰沒有一把登記在這個人名下。/ None of the offered keys is registered to this person.
    NoKey,
    /// 有登記，但都到期了（gateway 不認到期的金鑰）。/ Registered, but every one has expired.
    Expired,
    /// 「個人 SSH 金鑰」功能對這個人關掉了：gateway 不認他的任何金鑰。/ Personal SSH keys are turned off for this person.
    KeysOff,
}

/// 裝置那一關：一把金鑰在那個帳號上的狀況。/ The device hop: one key on that account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceState {
    /// Telepy 裝好了，還在那個檔案裡（沒看檔案就照紀錄）。/ Telepy installed it, and the file has it (by the records when it wasn't looked at).
    Installed,
    /// 沒有裝好的紀錄，但檔案裡有（別的方式加的）。/ Not installed by Telepy, but in the file.
    AddedByHand,
    /// Telepy 的紀錄說裝好了，剛剛去看卻證實不了（[`InFile::Unreadable`]）。/ Installed by Telepy's records, and looking just now
    /// couldn't confirm it ([`InFile::Unreadable`]).
    Unverified,
    /// 在清單上，檔案裡沒有：還沒裝上去（裝置離線、同步排隊中或正在寫），或裝過又被拿掉（同步會放回去）。
    /// On the list and not in the file: not installed yet (offline, queued or being written), or taken out since (the sync puts it back).
    Pending,
    /// 在清單上，檔案裡沒有，而且同步那個帳號失敗了，還在等下一次。/ On the list and not in the file; syncing that account failed and waits for the next try.
    Error,
    /// 不在清單上，剛剛看過檔案也不在（[`needs_look`]）：裝置會拒絕。/ Not on the list, and not in the file looked at just now
    /// ([`needs_look`]): refused.
    NotOnDevice,
    /// 不在清單上；這次沒有看到檔案（離線、要先在網頁確認、讀不到、沒讀過也沒要求現在看），或不知道裝置讀的是不是那個檔，所以不確定
    /// 有沒有別的方式加進去。
    /// Not on the list, and the file wasn't seen for this (offline, a confirmation in the web first, not readable, never read
    /// and not asked to look now) or may not be the one the device reads, so it may have been added another way.
    NotListed,
    /// 沒有能過 gateway 的金鑰，裝置那一關無從看起。/ No key passes the gateway, so the device hop can't be judged.
    Unknown,
}

impl DeviceState {
    /// 越小越好：挑送出的金鑰裡最可能進得去的那把。/ Lower is better: picks the offered key most likely to get in.
    fn rank(self) -> u8 {
        match self {
            Self::Installed => 0,
            Self::AddedByHand => 1,
            Self::Unverified => 2,
            Self::Pending => 3,
            Self::Error => 4,
            Self::NotListed => 5,
            Self::NotOnDevice => 6,
            Self::Unknown => 7,
        }
    }

    pub fn gets_in(self) -> bool {
        matches!(self, Self::Installed | Self::AddedByHand)
    }

    /// 該現在看而看不了（離線、要先在網頁確認、說了不用看）：上次看到的「不在」只能算不確定，其他照舊。
    /// It should have been looked at now and can't be (offline, a confirmation in the web first, told not to): a "no" by the
    /// last look is only "not sure"; everything else stands.
    pub fn without_a_look(self) -> Self {
        if self == Self::NotOnDevice { Self::NotListed } else { self }
    }
}

/// 一把金鑰在一個帳號上，Telepy 這邊知道的。/ What Telepy itself knows of one key on one account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
    /// 在這條通道的清單上，而且是給這個帳號的。/ On the tunnel's list, for this account.
    pub listed: bool,
    /// 有裝好的紀錄。/ Recorded as installed.
    pub installed: bool,
    /// 紀錄跟檔案對過了。沒有的話，那筆紀錄說明不了什麼：同步先記下要裝的，再寫檔。
    /// Records and file were found to agree. Until then the record proves nothing: a sync records what it is about to install and
    /// writes the file after.
    pub settled: bool,
    /// 那個帳號上次同步失敗了，還在等下一次（`DeviceKeys::waits_to_retry`）。/ The account's last sync failed, and it waits for the next (`DeviceKeys::waits_to_retry`).
    pub failed: bool,
}

/// 那個帳號的檔案怎麼說這把金鑰。知道裝置讀的就是那個檔（`FileSnapshot::no_other`），裡面沒有才算「不在」。
/// What the account's file says about the key. A key that isn't in it counts as a "no" only when that is known to be the file
/// the device reads (`FileSnapshot::no_other`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InFile {
    Yes,
    No,
    /// 說不準，這次也沒有去看。/ It can't be told, and nothing looked for this answer.
    Unread,
    /// 剛剛去看，還是說不準：讀不到，或不知道裝置讀的是哪個檔。/ Looked just now and it still can't be told: not readable, or
    /// not known which file the device reads.
    Unreadable,
}

/// 擋在路上的東西，照路徑順序（先修前面的）。/ What stands in the way, in path order (fix the first one first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    KeysOff,
    NoKey,
    KeyExpired,
    /// 看得到隧道，但沒有任何能用的帳號（只看狀態的分享）。/ Sees the tunnel, may use no account (status-only share).
    NoAccess,
    AccountNotAllowed,
    StepUp,
    Offline,
    NotOnDevice,
    /// 不確定（見 [`DeviceState::NotListed`]）。/ Uncertain (see [`DeviceState::NotListed`]).
    NotListed,
    Unverified,
    Pending,
    SyncError,
}

/// 送出的金鑰裡、屬於這個人的那幾把（照送出的順序）。/ The offered keys that are this person's, in offered order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mine {
    pub fingerprint: String,
    pub expired: bool,
}

pub fn gateway_state(keys_off: bool, mine: &[Mine]) -> GatewayState {
    if keys_off {
        GatewayState::KeysOff
    } else if mine.iter().any(|k| !k.expired) {
        GatewayState::Ok
    } else if mine.is_empty() {
        GatewayState::NoKey
    } else {
        GatewayState::Expired
    }
}

/// 一把金鑰在那個帳號上的狀況，跟金鑰面板同一條規則（`view::build`）：檔案說得出來就照檔案，說不準才照 Telepy 的紀錄。
/// How one key stands on that account, by the rule of the key panel (`view::build`): the file decides, and Telepy's records
/// speak only where it can't.
pub fn device_state(known: Known, file: InFile) -> DeviceState {
    match (known, file) {
        (Known { listed: true, installed: true, .. }, InFile::Yes) => DeviceState::Installed,
        (_, InFile::Yes) => DeviceState::AddedByHand,
        (Known { listed: false, .. }, InFile::No) => DeviceState::NotOnDevice,
        (Known { listed: false, .. }, InFile::Unread | InFile::Unreadable) => DeviceState::NotListed,
        (Known { installed: true, settled: true, .. }, InFile::Unread) => DeviceState::Installed,
        (Known { installed: true, settled: true, .. }, InFile::Unreadable) => DeviceState::Unverified,
        (Known { failed: true, .. }, _) => DeviceState::Error,
        (_, _) => DeviceState::Pending,
    }
}

/// 這個答案要不要先登入裝置、現在看一次檔案。問的人要知道現在的樣子（`read_now`，`telepy keys check`）就看。不然只有「不在」要看：
/// 它會讓 `telepy ssh` 停下來，一定要現在看過才說。其他的不擋人，看一次卻要登入一次，每次 `telepy ssh` 都多等半秒，而金鑰真的不在了
/// OpenSSH 自己會說。
/// Whether this answer takes signing in to the device and looking at the file now. It does when whoever asks wants to know how
/// it is now (`read_now`, `telepy keys check`); else only for a "not there", which stops `telepy ssh` and is only said after
/// looking now. The others stop nobody, while a look is a sign-in, half a second more before every `telepy ssh`, and OpenSSH
/// says so itself when the key is gone.
pub fn needs_look(state: DeviceState, read_now: bool) -> bool {
    read_now || state == DeviceState::NotOnDevice
}

/// 最好的那把（同樣好時取先送出的）。/ The best of the candidates (the first offered on a tie).
pub fn best(states: &[DeviceState]) -> Option<usize> {
    states.iter().enumerate().min_by_key(|(i, s)| (s.rank(), *i)).map(|(i, _)| i)
}

/// 判斷要的事實。/ The facts the verdict needs.
#[derive(Debug, Clone, Copy)]
pub struct Facts {
    pub gateway: GatewayState,
    /// `permissions::can_reach_device`：擁有者 / ADMIN / 至少一個允許的帳號。/ Owner, ADMIN or ≥ 1 allowed account.
    pub reach: bool,
    pub account_allowed: bool,
    /// 敏感隧道而且這個人最近沒在網頁確認過。/ A step-up tunnel without a recent web confirmation.
    pub step_up: bool,
    pub online: bool,
    pub device: DeviceState,
}

/// 照路徑順序列出擋路的東西；空的 = Telepy 知道的部分都沒問題。
/// What stands in the way, in path order; empty = nothing Telepy knows of.
pub fn problems(f: &Facts) -> Vec<Problem> {
    let mut out = Vec::new();
    match f.gateway {
        GatewayState::Ok => {}
        GatewayState::KeysOff => out.push(Problem::KeysOff),
        GatewayState::NoKey => out.push(Problem::NoKey),
        GatewayState::Expired => out.push(Problem::KeyExpired),
    }
    if !f.reach {
        out.push(Problem::NoAccess);
    } else if !f.account_allowed {
        out.push(Problem::AccountNotAllowed);
    }
    if f.step_up {
        out.push(Problem::StepUp);
    }
    if !f.online {
        out.push(Problem::Offline);
    }
    if f.gateway == GatewayState::Ok && f.account_allowed {
        match f.device {
            DeviceState::NotOnDevice => out.push(Problem::NotOnDevice),
            DeviceState::NotListed => out.push(Problem::NotListed),
            DeviceState::Unverified => out.push(Problem::Unverified),
            DeviceState::Pending => out.push(Problem::Pending),
            DeviceState::Error => out.push(Problem::SyncError),
            DeviceState::Installed | DeviceState::AddedByHand | DeviceState::Unknown => {}
        }
    }
    out
}

/// 讓這把金鑰進到那個帳號，清單那一列要選哪些帳號：不在清單上（或只經由金鑰群組）= 只有這個帳號；
/// 已經直接在清單上但只選了別的帳號 = 原本的加上這個；選「全部」= 不用改（None）。跟網頁「加我的金鑰」一樣，
/// 絕不擴大成「每個帳號」。
/// The accounts the list entry should name so the key reaches this account: not listed directly = only this account;
/// listed for other accounts = those plus this one; listed for all = nothing to change (None). Like the web's "Add my
/// keys", never widened to every account.
pub fn place_accounts(direct: Option<Option<&[i64]>>, account_id: i64) -> Option<Vec<i64>> {
    match direct {
        None => Some(vec![account_id]),
        Some(None) => None,
        Some(Some(ids)) if ids.contains(&account_id) => None,
        Some(Some(ids)) => {
            let mut v: Vec<i64> = ids.to_vec();
            v.push(account_id);
            v.sort_unstable();
            v.dedup();
            Some(v)
        }
    }
}

/// `SHA256:<43 個 base64 字>`（OpenSSH 的指紋格式；`=` 可有可無）。/ An OpenSSH SHA256 fingerprint.
pub fn valid_fingerprint(fp: &str) -> bool {
    let Some(b64) = fp.strip_prefix("SHA256:") else { return false };
    let b64 = b64.trim_end_matches('=');
    b64.len() == 43 && b64.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mine(expired: &[bool]) -> Vec<Mine> {
        expired.iter().enumerate().map(|(i, e)| Mine { fingerprint: format!("fp{i}"), expired: *e }).collect()
    }

    #[test]
    fn the_gateway_hop() {
        assert_eq!(gateway_state(false, &[]), GatewayState::NoKey);
        assert_eq!(gateway_state(false, &mine(&[true])), GatewayState::Expired);
        assert_eq!(gateway_state(false, &mine(&[true, false])), GatewayState::Ok);
        // 功能關掉：有金鑰也沒用。/ Feature off: keys don't help.
        assert_eq!(gateway_state(true, &mine(&[false])), GatewayState::KeysOff);
    }

    #[test]
    fn the_device_hop() {
        use DeviceState::*;
        let absent = Known { listed: false, installed: false, settled: true, failed: false };
        let (queued, half_way) = (Known { listed: true, ..absent }, Known { listed: true, installed: true, settled: false, failed: false });
        // (Telepy 知道的, 檔案裡有, 檔案裡沒有, 沒看過, 剛剛看不到)。/ (what Telepy knows, in the file, not in it, never seen, unreadable just now).
        let cases = [
            ("not on the list", absent, [AddedByHand, NotOnDevice, NotListed, NotListed]),
            // 清單上的還沒裝好，但檔案裡已經有（手動加過）：照樣進得去。/ Listed, not installed, yet in the file: it works.
            ("queued", queued, [AddedByHand, Pending, Pending, Pending]),
            ("its sync failed", Known { failed: true, ..queued }, [AddedByHand, Error, Error, Error]),
            ("installed", Known { installed: true, ..queued }, [Installed, Pending, Installed, Unverified]),
            ("installed, and a later sync failed", Known { installed: true, failed: true, ..queued }, [Installed, Error, Installed, Unverified]),
            // 先記下、還沒寫好（或沒寫成）：紀錄不算數，檔案裡有才算。/ Recorded and not written yet (or it didn't work): only the file counts.
            ("recorded ahead of the write", half_way, [Installed, Pending, Pending, Pending]),
            ("recorded, and the write failed", Known { failed: true, ..half_way }, [Installed, Error, Error, Error]),
            ("being taken off", Known { installed: true, ..absent }, [AddedByHand, NotOnDevice, NotListed, NotListed]),
        ];
        for (what, known, states) in cases {
            assert_eq!([InFile::Yes, InFile::No, InFile::Unread, InFile::Unreadable].map(|file| device_state(known, file)), states, "{what}");
        }
        assert_eq!(best(&[NotListed, Pending, Installed]), Some(2));
        assert_eq!(best(&[Pending, Unverified]), Some(1), "one that was there beats one that never was");
        assert_eq!(best(&[Pending, Pending]), Some(0), "a tie goes to the key ssh offers first");
        assert_eq!(best(&[NotOnDevice, NotListed]), Some(1), "uncertain beats certainly refused");
        assert_eq!(best(&[]), None);
    }

    #[test]
    fn only_a_no_takes_a_look_unasked_and_without_one_it_is_not_sure() {
        use DeviceState::*;
        for state in [Installed, AddedByHand, Unverified, Pending, Error, NotListed] {
            assert_eq!((needs_look(state, false), needs_look(state, true), state.without_a_look()), (false, true, state));
        }
        assert_eq!((needs_look(NotOnDevice, false), needs_look(NotOnDevice, true), NotOnDevice.without_a_look()), (true, true, NotListed));
    }

    fn facts() -> Facts {
        Facts { gateway: GatewayState::Ok, reach: true, account_allowed: true, step_up: false, online: true, device: DeviceState::Installed }
    }

    #[test]
    fn problems_come_in_path_order() {
        assert!(problems(&facts()).is_empty());
        assert!(problems(&Facts { device: DeviceState::AddedByHand, ..facts() }).is_empty());
        assert_eq!(problems(&Facts { device: DeviceState::NotListed, ..facts() }), [Problem::NotListed]);
        assert_eq!(problems(&Facts { device: DeviceState::Unverified, ..facts() }), [Problem::Unverified]);
        assert_eq!(problems(&Facts { device: DeviceState::Error, ..facts() }), [Problem::SyncError]);
        // 沒有金鑰：裝置那一關不看（無從看起），其他獨立的照列。/ No key: the device hop is skipped, independent ones still listed.
        let f = Facts { gateway: GatewayState::NoKey, online: false, device: DeviceState::Unknown, ..facts() };
        assert_eq!(problems(&f), [Problem::NoKey, Problem::Offline]);
        let f = Facts { gateway: GatewayState::Expired, step_up: true, device: DeviceState::Unknown, ..facts() };
        assert_eq!(problems(&f), [Problem::KeyExpired, Problem::StepUp]);
        // 連不到裝置：帳號那一項不重複說。/ No access at all: the account isn't mentioned separately.
        let f = Facts { reach: false, account_allowed: false, device: DeviceState::Unknown, ..facts() };
        assert_eq!(problems(&f), [Problem::NoAccess]);
        let f = Facts { account_allowed: false, device: DeviceState::NotListed, ..facts() };
        assert_eq!(problems(&f), [Problem::AccountNotAllowed], "an account you may not use has no device hop to judge");
        // 離線又排隊中：兩個都說（上線後就會裝上）。/ Offline and queued: both (it installs once the device is back).
        let f = Facts { online: false, device: DeviceState::Pending, ..facts() };
        assert_eq!(problems(&f), [Problem::Offline, Problem::Pending]);
        assert_eq!(problems(&Facts { gateway: GatewayState::KeysOff, device: DeviceState::Unknown, ..facts() }), [Problem::KeysOff]);
    }

    #[test]
    fn placing_never_widens_to_every_account() {
        assert_eq!(place_accounts(None, 7), Some(vec![7]));
        assert_eq!(place_accounts(Some(None), 7), None);
        assert_eq!(place_accounts(Some(Some(&[7, 9])), 7), None);
        assert_eq!(place_accounts(Some(Some(&[9, 3])), 7), Some(vec![3, 7, 9]));
    }

    #[test]
    fn fingerprints() {
        assert!(valid_fingerprint("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU"));
        assert!(valid_fingerprint("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="));
        assert!(!valid_fingerprint("MD5:aa:bb"));
        assert!(!valid_fingerprint("SHA256:short"));
        assert!(!valid_fingerprint("SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSu\"U"));
    }
}
