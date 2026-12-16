import type { peopleGroups as source } from "../en/peopleGroups.ts";

export const peopleGroups: Record<keyof typeof source, string> = {
    "peopleGroups.title": "グループ",
    "peopleGroups.description": "グループを使うと、同じ人たちにまとめてトンネルを共有できます。自分が作ったグループと、参加しているグループがあります。トンネルページのトンネルグループ（トンネルを整理するフォルダー）やキーグループとは別のものです。",
    "peopleGroups.memberOf": "参加しているグループ",
    "peopleGroups.memberOfHint": "ほかの人が管理していて、トンネルが共有されているグループです。誰かが作ったグループは自分で抜けられます。管理者が管理するグループや会社のアカウントから同期されるグループは、そちらでしか変わりません。",
    "peopleGroups.memberOfNone": "トンネルを共有できるグループには参加していません。",
    "peopleGroups.noTunnels": "このグループと共有されていて、あなたに見えるトンネルはありません。",
    "peopleGroups.through": "このグループ経由でこのトンネルを使っています",
    "peopleGroups.otherWay": "別の経路（自分の共有や別のグループ）でもこのトンネルを使えるので、そちらが優先されます",
    "peopleGroups.otherWayShort": "別経路",
    "peopleGroups.keeper.you": "自分が管理",
    "peopleGroups.keeper.owner": "{owner} さんが管理",
    "peopleGroups.keeper.admins": "管理者が管理",
    "peopleGroups.keeper.synced": "会社のアカウントから同期",
    "peopleGroups.searchMembers": "メンバーを検索",
    "peopleGroups.moreCount": "ほか {count} 件",
    "peopleGroups.showLess": "折りたたむ",
};
