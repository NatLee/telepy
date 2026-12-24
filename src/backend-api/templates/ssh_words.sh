# --- telepy ssh words ---------------------------------------------------------------------------------------------
# The one place that reads a command (a running process, a crontab or rc.local line, a script, a systemd unit, a
# launchd plist, a compose file, what docker inspect prints) for what it says about an ssh connection. Everything
# that asks "which key, which port, which known_hosts, which forward" reads these facts; nothing else splits a command:
# what asks for the words themselves (which script a crontab line starts) gets them from here too (ssh_words).
#
# Words first, as sh splits them: blanks (a space or a tab) part words, '…' and "…" group and are taken away (in "…",
# a backslash keeps " \ $ ` literal), a backslash outside quotes keeps the next character, a backslash at the end of
# a line joins the next one. A quote with no partner on its line is a plain character: a running process has lost its
# quotes. So is a ' right after a letter or a digit (O'Brien; -i'/k' is the exception): two such names on one line are
# no pair. A stray quote, in a comment or anywhere, reaches no further than its line. Each line is a command of its own: a value never comes from the next line. Comments are read like any text,
# as they always were. ; | < > part words as well; & ( ) do at either end of one (inside it they are part of a name,
# as a running process shows it). So does what holds a list together: a ( [ { before a quote, a ( after =, a , ) ] }
# after a quote or a comma at the end of a word (args=("-p" "22"), ["a", "b"]). A plist's <string>s are words as they are, one argument each.
#
# What a word holds is read by these same rules: the value of an assignment (DEST=user@host, Environment="KEY_FILE=…",
# --env=SSH_REMOTE_PORT=…), what is glued to an option that takes a value (-eSSH_REMOTE_PORT=…), and a word with blanks
# that no option took as its value, which is a command (sh -c 'ssh …', SSH_ARGS="-i … -p …", ProxyCommand="…").
#
# A variable the text sets above is filled in where it is used (sshPort=2222 … -p "$sshPort"), with the first value it
# is given (a later one is a fallback: [ -f "$KH" ] || KH=/dev/null), but not inside a ProxyCommand (a jump host's port).
# One it does not set stays as it is written, and an alias or a port that is only such a name says nothing.
#
# Then what the words say, one fact a line, "<kind> <value>":
#   identity          -i, IdentityFile, the built-in client's --identity, a name ending in KEY_FILE=, a mount at /id_rsa
#   proxy_port        a port inside a ProxyCommand (a jump host's, as a rule)
#   port              -p, Port, a name ending in Port= or SSH_REMOTE_PORT, the port of --server / --tcp
#   known_hosts       UserKnownHostsFile (each file of the value; on a process line, which lost its quotes, the words
#                     after it that look like paths too)
#   known_hosts_flag  the built-in client's --known-hosts
#   known_hosts_mount a mount at /known_hosts (one path, a space in it or not)
#   alias             HostKeyAlias
#   host_key          the built-in client's --host-key ("[host] <type> <key>")
#   forward           -R's value          carrier_forward  --forward's value
#   dbclient          the command is dropbear's dbclient
#   dest              a user@host word, or an ssh:// address (its port is a port)
#    server           the host:port of --server / --tcp
# ssh's short options are read as its getopt reads them (-NR 0:…, -p24242, -oPort=1, -i key). The option names
# (UserKnownHostsFile …) are ssh's, any case, with = or blanks before the value; Port is any case after -o only, so a
# PORT=8080 of the environment is not one.
# (The join script runs with set -u: nothing here may read a parameter or a variable that is not given.)
ssh_facts() {
    printf '%s\n' "$1" | awk -v sq="'" -v dq='"' -v only_words="${2:-}" '
# out[1..n] = the words, out["q" n] = 1 when some of it was in quotes.
function words(s, out,    n, i, L, c, w, have, rest, j, k, d, e, inner, closed, q) {
    n = 0; w = ""; have = 0; q = 0; i = 1; L = length(s)
    while (i <= L) {
        c = substr(s, i, 1)
        if (c == " " || c == "\t" || c == "\r") { if (have) { out[++n] = w; out["q" n] = q; w = ""; have = q = 0 } i++; continue }
        if (c == "\\" && i < L) { w = w substr(s, i + 1, 1); have = 1; i += 2; continue }
        if (c == sq && !(have && w !~ /^-[A-Za-z]+$/ && !index("=:,;[]{}()$\\/.~_@%+-" sq dq, substr(s, i - 1, 1)))) {
            rest = substr(s, i + 1); j = index(rest, sq)
            if (j == 0) { w = w c; have = 1; i++; continue }
            w = w substr(rest, 1, j - 1); have = q = 1; i += j + 1; continue
        }
        if (c == dq) {
            k = i + 1; inner = ""; closed = 0
            while (k <= L) {
                d = substr(s, k, 1)
                if (d == "\\" && k < L) {
                    e = substr(s, k + 1, 1)
                    if (e == dq || e == "\\" || e == "$" || e == "`") { inner = inner e; k += 2; continue }
                }
                if (d == dq) { closed = 1; break }
                inner = inner d; k++
            }
            if (!closed) { w = w c; have = 1; i++; continue }
            w = w inner; have = q = 1; i = k + 1; continue
        }
        if (index(";&|()<>", c) && match(substr(s, i), /^[;&|()<>]+/) && (!have || c ~ /[;|<>]/ || substr(s, i + RLENGTH, 1) ~ /^[ \t\r]?$/)) {
            if (have) { out[++n] = w; out["q" n] = q; w = ""; have = q = 0 }
            out[++n] = substr(s, i, RLENGTH); out["q" n] = 0; i += RLENGTH; continue
        }
        # List punctuation; d = the character before, e = the one after.
        if (index("([{,)]}", c)) {
            d = (i > 1) ? substr(s, i - 1, 1) : " "; e = substr(s, i + 1, 1)
            if ((index("([{", c) && ((e == dq || e == sq) && (!have || d == "=") || c == "(" && d == "=")) || (index(",)]}", c) && (d == dq || d == sq)) || (c == "," && (e == "" || e ~ /[ \t]/))) {
                if (have) { out[++n] = w; out["q" n] = q; w = ""; have = q = 0 }
                i++; continue
            }
        }
        w = w c; have = 1; i++
    }
    if (have) { out[++n] = w; out["q" n] = q }
    return n
}
function fill(v,    out, ref, name) {
    if (in_proxy) return v
    out = ""
    while (match(v, /\$\{?[A-Za-z_][A-Za-z0-9_]*\}?/)) {
        ref = name = substr(v, RSTART, RLENGTH); gsub(/[^A-Za-z0-9_]/, "", name)
        out = out substr(v, 1, RSTART - 1) ((name in VAR) ? VAR[name] : ref)
        v = substr(v, RSTART + RLENGTH)
    }
    return out v
}
function emit(kind, v) { v = fill(v); if (v != "") print kind " " v }
# A port as it is written: the digits a value starts with (24242, or the 2222 of a flow-style list "2222,").
# 8080:80 is what docker publishes, not a port dialled. One inside a ProxyCommand is that of a jump host, as a rule.
function port(v) { v = fill(v); if (match(v, /^[0-9]+/) && substr(v, RLENGTH + 1, 1) != ":") emit(in_proxy ? "proxy_port" : "port", substr(v, 1, RLENGTH)) }
function xml(s) {
    gsub(/&lt;/, "<", s); gsub(/&gt;/, ">", s); gsub(/&quot;/, dq, s); gsub(/&apos;/, sq, s); gsub(/&amp;/, "\\&", s)
    return s
}
function option_name(x, dash_o) { return x == "Port" || tolower(x) ~ (dash_o ? "^(userknownhostsfile|hostkeyalias|identityfile|port)$" : "^(userknownhostsfile|hostkeyalias|identityfile)$") }
# Can this word only be the value of the option before it? An option or a NAME=… is read on its own as well.
function value(x) { return x !~ /^(-|[A-Za-z_][A-Za-z0-9_]*=)/ }
# Does this word start with a name that is read below, with its value?
function known(x, dash_o,    m) {
    m = match(x, /[= \t]/)
    if (!m) return 0
    return x ~ /^(--(identity|known-hosts|server|tcp|forward|host-key)|[A-Za-z0-9_]*(SSH_REMOTE_PORT|KEY_FILE|Port))=/ || option_name(substr(x, 1, m - 1), dash_o)
}
# An ssh option given as "Name value" / "Name=value": after -o, in a config line, or cut in two by a process line that
# lost its quotes. nx = the next word, dash_o = it follows -o. Returns 0 = not one of these, 1 = read, 2 = read, and the next word was its value.
function option(x, nx, dash_o,    lx, key, rest, used, v, nv, t) {
    lx = tolower(x)
    if (!match(lx, /^(userknownhostsfile|hostkeyalias|identityfile)/) && !match(dash_o ? lx : x, dash_o ? "^port" : "^Port")) return 0
    key = substr(lx, 1, RLENGTH); rest = substr(x, RLENGTH + 1)
    if (rest != "" && rest !~ /^[ \t]*=/ && rest !~ /^[ \t]/) return 0
    sub(/^[ \t]*=?[ \t]*/, "", rest)
    used = 1
    if (rest == "") { rest = nx; used = 2 }
    # ssh splits the value by these same rules (Port="22", several known_hosts files).
    nv = words(fill(rest), V)
    if (key == "userknownhostsfile") { for (t = 1; t <= nv; t++) emit("known_hosts", V[t]); known_hosts_open = 1 }
    else if (!nv) return used
    else if (key == "hostkeyalias") { if (V[1] !~ /\$/) emit("alias", V[1]) }
    else if (key == "identityfile") emit("identity", V[1])
    else port(V[1])
    return used
}
function facts(W, n,    k, x, nx, b, p, f, v, name, val, glued, hk, m, skip, c, read, r, dash_o, assigned, ssh, there) {
    known_hosts_open = 0
    for (k = 1; k <= n; k++) {
        x = W[k]; nx = (k < n) ? W[k + 1] : ""; read = assigned = 0
        dash_o = (k > 1 && W[k - 1] ~ /^-[A-Za-z0-9]*o$/)
        # The word an option took as its value is read there only.
        if (skip[k]) continue
        # More files after a UserKnownHostsFile value: a process line lost the quotes that held them together (so
        # neither has any).
        if (known_hosts_open) {
            if (!W["q" k] && x ~ /^[\/~%$]/) { emit("known_hosts", x); continue }
            known_hosts_open = 0
        }
        if (tolower(x) ~ /^-oproxy(jump|command)[= \t]/) { x = substr(x, 3); dash_o = 1 }
        # The jump host has a port of its own, not the one this command dials.
        if (dash_o && tolower(x) ~ /^proxyjump/) continue
        if (match(x, /^[A-Za-z_][A-Za-z0-9_]*=/)) { name = substr(x, 1, RLENGTH - 1); v = substr(x, RLENGTH + 1); if (name != "HOME" && !(name in VAR)) VAR[name] = fill(v) }
        if (dash_o && tolower(x) ~ /^proxycommand/) { in_proxy++; sub(/^[A-Za-z]+[ \t]*=?[ \t]*/, "", x); line(x); in_proxy--; known_hosts_open = 0; continue }
        # An assignment, or --env=…: its value is what is read (the names known below keep theirs).
        while (!known(x, dash_o) && match(x, /^(--[A-Za-z-]+|[A-Za-z_][A-Za-z0-9_]*)=/)) {
            if (x !~ /^-/) assigned = 1
            x = substr(x, RLENGTH + 1)
        }
        # Options inside one word ("-i /k -p 24242", "exec docker run -v …") make it a command, whatever else it looks like.
        if (!known(x, dash_o) && (x ~ /[ \t]-[A-Za-z-]/ || x ~ /^-[A-Za-z0-9]+[ \t]/)) { line(x); known_hosts_open = 0; continue }
        # (Asked first: a Mac awk takes the square of the length to find no / in a long word.)
        b = x; if (index(b, "/")) sub(/.*\//, "", b)
        if (b == "dbclient") print "dbclient yes"
        # ssh itself, also as ${SSH_BIN:-ssh}; the ssh of an rsync -e is not what takes the -R.
        if (b ~ /(^|[^A-Za-z0-9_])(autossh|ssh|dbclient)[}]?$/ && ssh == "") ssh = 1
        if (b == "rsync") ssh = 0
        if (x ~ /^[;&|()]+$/) ssh = there = ""
        # What follows the destination, options and their values aside, runs on the other side (ssh x@h chmod -R "$1" …).
        if (there == 1 && x !~ /^-/ && W[k - 1] !~ /^-[A-Za-z0-9]*[BbcDEeFIiJLlmOoPpQRSWw]$/) there = 2
        if (ssh && x ~ /@/ && x !~ /^-/ && !there) there = 1
        if (x ~ /^[^ \t:\/@=]+@[A-Za-z0-9._:-]+$/) emit("dest", x)
        if (x ~ /^ssh:\/\/[^\/]/) {
            c = substr(x, 7); sub(/\/.*/, "", c)
            if (match(c, /:[0-9]+$/)) { v = substr(c, RSTART + 1); c = substr(c, 1, RSTART - 1); port(v) }
            emit("dest", c)
        }
        if (x ~ /^--[A-Za-z]/) {
            name = x; val = nx; glued = 0
            if (index(x, "=")) { name = substr(x, 1, index(x, "=") - 1); val = substr(x, index(x, "=") + 1); glued = 1 }
            read = 1
            if (name == "--identity") emit("identity", val)
            else if (name == "--known-hosts") emit("known_hosts_flag", val)
            else if (name == "--server" || name == "--tcp") emit("server", val)
            else if (name == "--forward") print "carrier_forward " (val == "" ? "-" : val)
            else if (name == "--host-key") {
                # Quoted, it is one word; a process line lost the quotes: the words up to the key.
                hk = val; m = glued ? k : k + 1
                if (hk !~ /[ \t]/) while (m < n && m - k < 3 && hk !~ /(^|[ \t])AAAA[A-Za-z0-9+\/=]*$/) { m++; hk = hk " " W[m] }
                emit("host_key", hk)
            } else read = 0
            if (read && !glued && value(nx)) skip[k + 1] = 1
        } else if (x ~ /^-[A-Za-z0-9]/) {
            for (p = 2; p <= length(x); p++) {
                f = substr(x, p, 1)
                # No option letter: the value of the one before it (docker -v/k:/id_rsa), read as the word it is.
                if (f !~ /[A-Za-z0-9]/) { x = substr(x, p); break }
                if (!index("BbcDEeFIiJLlmOoPpQRSWw", f)) continue
                v = substr(x, p + 1)
                if (f == "i" || f == "p" || f == "R") {
                    read = 1
                    if (v == "") { v = nx; if (value(nx)) skip[k + 1] = 1 }
                    if (f == "i") emit("identity", v)
                    # A forward that is only a variable nobody set here is one after ssh, not after rsync -R.
                    else if (f == "R") { if ((ssh && there != 2) || fill(v) !~ /^\$[{]?[A-Za-z0-9_]+[}]?$/) emit("forward", v) }
                    else port(v)
                } else if (f == "J") { x = ""; if (v == "") skip[k + 1] = 1 }
                else if (v != "") { x = v; dash_o = (f == "o") }
                break
            }
        }
        r = option(x, nx, dash_o)
        if (r) read = 1
        if (r == 2) skip[k + 1] = 1
        if (r && (W["q" k] || (r == 2 && W["q" (k + 1)]))) known_hosts_open = 0
        if (match(x, /^[\[{]?[A-Za-z0-9_]*SSH_REMOTE_PORT[=:]/) || (!r && match(x, /^[A-Za-z_][A-Za-z0-9_]*Port=/))) { read = 1; v = substr(x, RLENGTH + 1); port(v == "" ? nx : v) }
        if (match(x, /^[A-Za-z0-9_]*KEY_FILE=/)) { read = 1; emit("identity", substr(x, RLENGTH + 1)) }
        # A mount (docker -v / --volume=, a compose volume): its source, never an environment entry (NAME=…).
        if (!assigned && match(x, /:\/id_rsa(:|$)/)) { read = 1; emit("identity", substr(x, 1, RSTART - 1)) }
        if (!assigned && match(x, /:\/known_hosts(:|$)/)) { read = 1; emit("known_hosts_mount", substr(x, 1, RSTART - 1)) }
        # Blanks inside and nobody read it: a command in quotes.
        if (!read && x ~ /[ \t]/) { line(x); known_hosts_open = 0 }
    }
}
function line(s,    W, n) { n = words(s, W); said(W, n) }
# What one command says; only its words, one a line, when that is all that was asked for (ssh_words).
function said(W, n,    k) { if (!only_words) { facts(W, n); return } for (k = 1; k <= n; k++) print W[k] }
{
    sub(/\r$/, "")
    s = buf $0; buf = ""
    # No command is this long: the files an installer carries, all on one line. A word is put together letter by letter,
    # which takes the square of its length (a megabyte: ten seconds on Linux, minutes on a Mac).
    if (length(s) > 65536) next
    # A plist: each <string> is one argument, and the arguments of one <array> are one command.
    if (s ~ /<string>/) {
        while (match(s, /<string>[^<]*<\/string>/)) { P[++pn] = xml(substr(s, RSTART + 8, RLENGTH - 17)); P["q" pn] = 1; s = substr(s, RSTART + RLENGTH) }
        # A string over several lines: read on until it closes; a line of it ends a command unless a backslash joins it.
        if (s ~ /<string>/) buf = (sub(/\\$/, "", s) ? s : s " ;") " "
        next
    }
    if (pn && s ~ /<\/array>/) { said(P, pn); for (k in P) delete P[k]; pn = 0; next }
    if (s ~ /^[ \t]*<([?!]|\/[A-Za-z]+>|[A-Za-z]+(>|\/>|[ \t]+[A-Za-z]+=))/) next
    if (match(s, /\\+$/) && RLENGTH % 2 == 1) { buf = substr(s, 1, length(s) - 1); next }
    line(s)
}
END { if (buf != "") line(buf); if (pn) said(P, pn) }'
}
# The words of a text ($1), one a line, split by the rules above: what a line starts is compared word by word.
ssh_words() { ssh_facts "$1" words; }
# The values of one kind of fact ($1) in facts ($2), one a line.
facts_of() { printf '%s\n' "$2" | sed -n "s/^$1 //p"; }
# One word, quoted so that ssh_facts (and sh) read it back as it is.
ssh_quote() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
