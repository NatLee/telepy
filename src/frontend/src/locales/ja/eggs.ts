import type { eggs as source } from "../en/eggs.ts";

export const eggs: Record<keyof typeof source, string> = {
    "eggs.tapiLabel": "Telepy の小さなおばけ Tapi",
    "eggs.found.title": "見つかっちゃった！",
    "eggs.found.body": "ぼくは Tapi。どのトンネルもふわっと通って見張ってるよ。",
    "eggs.lunarNewYear": "春節おめでとう！すべてが順調にいきますように。",
    "eggs.birthday": "今日で Telepy は {age} 歳。いつも使ってくれてありがとう！",
    "eggs.nextToIt": "もしかして隣に座ってる？",
    "eggs.sandwich.okay": "はい。",
    "eggs.sandwich.makeItYourself": "は？自分で作って。",
    "eggs.console.hi": "やあ、Tapi だよ。Telepy のトンネルをふわふわ漂う小さなおばけなんだ。",
    "eggs.console.source": "仕組みが気になる？Telepy はオープンソースです（AGPL-3.0）：{url}",
    "eggs.console.cli": "ターミナル派なら telepy CLI を入れて `telepy dig` を試してみて。",

    "eggs.found.unlocked": "「あなたの Tapi」が解放されました：環境設定 → 一般 → Telepy について。",
    "eggs.found.banked": "クレジットからのプレゼントも届いてるよ：毎日ちがう色になれるんだ。",
    "eggs.peek.label": "Tapi がのぞいています — つかまえて！",
    "eggs.peek.caught": "見つかっちゃった！",
    "eggs.peek.body": "トンネルの様子を見に来ただけ。もう行くね〜",
    "eggs.cheer.title": "トンネルがつながりました！",
    "eggs.cheer.body": "ときどき中を漂って、見守っておくね。",
    "eggs.search.tapi": "Tapi に聞こえたみたい — 画面のいちばん下を見て。",
    "eggs.halloween": "ハッピーハロウィン — Tapi はおばけに仮装しています。",
};
