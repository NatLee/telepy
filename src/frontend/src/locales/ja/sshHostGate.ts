import type { sshHostGate as source } from "../en/sshHostGate.ts";

export const sshHostGate: Record<keyof typeof source, string> = {
    "sshHostGate.title": "ドアが違います。こちらは SSH 用です",
    "sshHostGate.body": "{ssh} はデバイスとノート PC が SSH でノックするドアです。人はもう一方のドアへ。Web は {web} にあり、ここでのサインインは拒否されます。",
    "sshHostGate.go": "{host} へ連れて行って",
    "sshHostGate.why": "わざと 2 つのドアに分けています。Web は自分のアドレス（とそれを守るもの）からしか入れず、SSH はサーバーへ直接届く名前を保ちます。",
    "sshHostGate.signSsh": "ssh",
    "sshHostGate.signWeb": "web",
};
