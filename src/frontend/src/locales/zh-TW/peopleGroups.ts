import type { peopleGroups as source } from "../en/peopleGroups.ts";

export const peopleGroups: Record<keyof typeof source, string> = {
    "peopleGroups.title": "群組",
    "peopleGroups.description": "群組讓你一次把通道分享給同一群人：這裡有你建立的群組，以及你所在的群組。通道頁的通道群組（整理通道的資料夾）和金鑰群組是另一回事。",
    "peopleGroups.memberOf": "你所在的群組",
    "peopleGroups.memberOfHint": "別人維護、有通道分享給它的群組。由某個人建立的群組可以自己退出；由管理員維護或由公司帳號同步的群組，只能在那邊改。",
    "peopleGroups.memberOfNone": "你目前不在任何可以分享通道的群組裡。",
    "peopleGroups.noTunnels": "沒有你看得到的通道分享給它。",
    "peopleGroups.through": "你是經由這個群組拿到這條通道的",
    "peopleGroups.otherWay": "你也有別的方式拿到這條通道（自己的分享或其他群組），以那個為準",
    "peopleGroups.otherWayShort": "另有來源",
    "peopleGroups.keeper.you": "你維護",
    "peopleGroups.keeper.owner": "{owner} 維護",
    "peopleGroups.keeper.admins": "管理員維護",
    "peopleGroups.keeper.synced": "由公司帳號同步",
    "peopleGroups.searchMembers": "搜尋成員",
    "peopleGroups.moreCount": "還有 {count} 個",
    "peopleGroups.showLess": "收起",
};
