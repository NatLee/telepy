# --- telepy ssh words (Windows) -----------------------------------------------------------------------------------
# The one place that reads a command (a running process, a task's or a service's command line, a Run value, a .ps1,
# .cmd, .vbs, .sh or compose file, what docker inspect prints) for what it says about an ssh connection: which key,
# which port, which known_hosts, which forward. The POSIX scripts' twin is ssh_words.sh: the same facts, the same
# reading of ssh's options; only how a word is quoted differs.
#
# Words first. Blanks (a space or a tab) part them. "…" and '…' group and are taken away: in "…", \" and "" are a
# quote (a Windows command line, VBScript) and so is `" (PowerShell); in '…', '' is one. A backslash is a character of
# a path everywhere else. A quote with no partner on its line is a plain character, and so is a ' right after a letter
# or a digit (C:\O'Brien; -i'C:\k' is the exception). ; | < > part words; & ( ) do at either end of one; the commas and
# brackets of a list do next to a quote (@('-i', 'C:\k'), ["a", "b"]). A line ending in ` or ^ (or a \ after a blank)
# or a comma, and a list @( … ) not closed yet, go on in the next one; any other line is a command of its own. A line
# that is a comment (#, REM, ::) says nothing.
#
# What a word holds is read by the same rules: the value of an assignment (SSH_ARGS="-i … -p …"), what is glued to an
# option, and a word with blanks that no option took (cmd /c "ssh …", "ssh -R $forward").
# A variable the text sets ($port = "22", set PORT=22; $port, %PORT% and !PORT! alike) is filled in where it is used, with the first value it is given;
# never inside a ProxyCommand. $env:NAME and %USERPROFILE% are left to whoever opens the path.
#
# A fact is a Kind and a Value: identity, port (never docker's 8080:80), proxy_port (one inside a ProxyCommand: a jump host's, as a rule),
# server (--server / --tcp host:port), known_hosts, known_hosts_flag
# (the built-in client's), known_hosts_mount, alias, forward, carrier_forward, dest (user@host).
# The option names are compared without a culture: in Turkish, "I" is no capital of "i".
$SshPieces = [regex](@'
(?<b>\s+)|"(?<d>(?:[^"\\`]|`["`$]|`(?!["`$])|\\+(?!["\\])|(?:\\\\)*\\"|(?:\\\\)+(?=")|"")*)"|(?:(?<![A-Za-z0-9])|(?<=(?:^|[\s"'(,=])-[A-Za-z]+))'(?<s>(?:[^']|'')*)'|(?<o>[;|<>]+|&+)|(?<l>[()\[\]{},])|(?<p>[^\s"';|<>&()\[\]{},]+)|(?<c>.)
'@.Trim())
$AnyCase = [Text.RegularExpressions.RegexOptions]'IgnoreCase, CultureInvariant'
$SshOption = New-Object regex '^(?:userknownhostsfile|hostkeyalias|identityfile|remoteforward)(?=[=\s]|$)', $AnyCase
$SshPortAfterO = New-Object regex '^port(?=[=\s]|$)', $AnyCase
# Nothing but a variable (its value is set somewhere else).
$SshVar = '(?:\$\{?(?:env:)?\w+\}?|%\w+%|!\w+!)'
$SshOnlyVar = "^$SshVar`$"
$SshKnownNames = '^(?:(?:--(?:identity|known-hosts|server|tcp|forward)|\w*(?:SSH_REMOTE_PORT|KEY_FILE))=|Port(?:[=\s]|$))'
# Facts already read, by text: one text is asked about several times. (A dictionary, not @{}: that ignores case.)
$SshSeen = New-Object 'System.Collections.Generic.Dictionary[string,object]'

function Get-SshWords([string]$Line) {
    $out = New-Object System.Collections.Generic.List[string]
    $w = ''; $have = $false; $quoted = $false
    foreach ($m in $SshPieces.Matches($Line)) {
        $end = $m.Index + $m.Length
        $next = $(if ($end -lt $Line.Length) { [string]$Line[$end] } else { ' ' })
        $wasQuoted = $quoted; $quoted = $false
        if ($m.Groups['p'].Success -or $m.Groups['c'].Success) { $w += $m.Value; $have = $true; continue }
        if ($m.Groups['b'].Success) { if ($have) { $out.Add($w) }; $w = ''; $have = $false; continue }
        if ($m.Groups['d'].Success) {
            $v = $m.Groups['d'].Value
            # \\" = one backslash and the end or a quote; \" = a quote.
            if ($v -match '\\(?:"|$)') { $v = $v -replace '(\\*)\1\\"', '$1"' -replace '(\\+)\1$', '$1' }
            $w += $v -replace '""', '"' -replace '`(["`$])', '$1'
            $have = $quoted = $true; continue
        }
        if ($m.Groups['s'].Success) {
            # PowerShell takes the typographic U+2018-U+201B for ' too, and doubles them the same way.
            $w += $m.Groups['s'].Value -replace '([''\u2018\u2019\u201A\u201B])\1', '$1'
            $have = $quoted = $true; continue
        }
        $c = $m.Value; $nextQuote = ($next -eq '"' -or $next -eq "'"); $nextBlank = ($next -match '\s')
        if ($m.Groups['o'].Success) { $parts = ($c[0] -ne [char]'&') -or -not $have -or $nextBlank }
        elseif ($c -eq '(') { $parts = $nextQuote -or -not $have -or $w -eq '@' -or $w.EndsWith('='); if ($w -eq '@') { $have = $false } }
        elseif ($c -eq '[' -or $c -eq '{') { $parts = $nextQuote -and (-not $have -or $w.EndsWith('=')) }
        elseif ($c -eq ',') { $parts = $wasQuoted -or $nextQuote -or $nextBlank -or $next -eq '$' }
        elseif ($c -eq ')') { $parts = $wasQuoted -or -not $have -or $nextBlank }
        else { $parts = $wasQuoted -or -not $have }
        if (-not $parts) { $w += $c; $have = $true; continue }
        if ($have) { $out.Add($w) }
        $w = ''; $have = $false
        # What ends a command is a word of its own, so no option takes its value from behind it.
        if ($m.Groups['o'].Success) { $out.Add($c) }
    }
    if ($have) { $out.Add($w) }
    return , $out
}
function Add-SshFact($State, [string]$Kind, [string]$Value) {
    $v = Expand-SshVar $State $Value
    if ($Kind -eq 'port') {
        if ($State.Proxy) { $Kind = 'proxy_port' }
        if ($v -notmatch '^[0-9]+(?![0-9:])') { return }; $v = $Matches[0] }
    if ($v) { $State.Facts.Add([pscustomobject]@{ Kind = $Kind; Value = $v }) }
}
function Expand-SshVar($State, [string]$Value) {
    if ($State.Proxy -or $Value -notmatch '[$%!]') { return $Value }
    $out = ''; $at = 0
    foreach ($m in [regex]::Matches($Value, '\$\(\$([A-Za-z_]\w*)\)|\$\{?(?!env:)([A-Za-z_]\w*)\}?|%([A-Za-z_]\w*)%|!([A-Za-z_]\w*)!')) {
        $name = $m.Groups[1].Value + $m.Groups[2].Value + $m.Groups[3].Value + $m.Groups[4].Value
        $out += $Value.Substring($at, $m.Index - $at) + $(if ($State.Var.ContainsKey($name)) { $State.Var[$name] } else { $m.Value })
        $at = $m.Index + $m.Length
    }
    return $out + $Value.Substring($at)
}
# "Name value" / "Name=value": after -o, in a config line, or a word of its own. $Rest = the words after it. Returns how
# many of them were its value, or -1 when this is none of ssh's options read here.
function Read-SshOption($State, [string]$Word, [bool]$DashO, [string[]]$Rest) {
    $name = $SshOption.Match($Word)
    if (-not $name.Success) { $name = $SshPortAfterO.Match($Word); if (-not $DashO -and $name.Value -cne 'Port') { return -1 } }
    if (-not $name.Success) { return -1 }
    $value = $Word.Substring($name.Length) -replace '^\s*=?\s*', ''
    $used = 0
    if (-not $value -and $Rest.Count) { $value = $Rest[0]; $used = 1; if ($value -eq '=' -and $Rest.Count -gt 1) { $value = $Rest[1]; $used = 2 } }
    # ssh parts the value by its own quotes. Without any, a Windows path may hold a space (C:\Users\John Smith\…): a new
    # file starts only where a path starts.
    $values = @($(if ($value.Contains('"')) { (Get-SshWords $value).ToArray() } else { $value -split '\s+(?=[A-Za-z]:[\\/]|[~%$/]|\\\\)' }) | Where-Object { $_ })
    if ($values.Count -eq 0) { return $used }
    switch ($name.Value.ToLowerInvariant()) {
        'userknownhostsfile' { foreach ($v in $values) { Add-SshFact $State 'known_hosts' $v } }
        # An alias that is only a variable nobody set says nothing.
        'hostkeyalias' { if ((Expand-SshVar $State $values[0]) -notmatch '\$') { Add-SshFact $State 'alias' $values[0] } }
        'identityfile' { Add-SshFact $State 'identity' $values[0] }
        # In a config file the port and the host are two words.
        'remoteforward' {
            if ($values[0] -match '^\S+$' -and $values[0] -notmatch ':[^\]]*:' -and $Rest.Count -gt $used -and $Rest[$used] -match ':[0-9]+$') { Add-SshFact $State 'forward' ($values[0] + ':' + $Rest[$used]); $used++ }
            else { Add-SshFact $State 'forward' ($value -replace '\s+', ':') }
        }
        default { Add-SshFact $State 'port' $values[0] }
    }
    return $used
}
function Read-SshLine($State, [string]$Line) {
    $words = Get-SshWords $Line
    $skip = 0; $ssh = $false; $there = 0
    for ($k = 0; $k -lt $words.Count; $k++) {
        # The word an option took as its value is read there only.
        if ($skip -gt 0) { $skip--; continue }
        $x = $words[$k]; $nx = $(if ($k + 1 -lt $words.Count) { $words[$k + 1] } else { '' })
        $dashO = $k -gt 0 -and $words[$k - 1] -cmatch '^-[A-Za-z0-9]*o$'
        $read = $false; $assigned = $false
        if ($x -match '^[;&|()]+$') { $ssh = $false; $there = 0 }
        if ($x -match '(?:^|[\\/])(?:auto)?ssh(?:\.exe)?$') { $ssh = $true }
        # What follows the destination, options and their values aside, runs on the other side (ssh x@h ls -R $dir).
        elseif ($ssh -and -not $x.StartsWith('-') -and $words[$k - 1] -cnotmatch '^-[A-Za-z0-9]*[BbcDEeFIiJLlmOoPpQRSWw]$') { if ($there) { $there = 2 } elseif ($x.Contains('@')) { $there = 1 } }
        # Can the next word only be the value of an option here? An option or a NAME=… is read on its own as well.
        $nextIsValue = $nx -notmatch '^(?:-|\w+=)'
        # $name = value (PowerShell); NAME=value and set NAME=value below.
        if ($x -match '^\$([A-Za-z_]\w*)$' -and $nx -eq '=' -and $k + 2 -lt $words.Count) {
            $name = $Matches[1]
            # Only a value that stands alone: 41000 + $slot is not 41000.
            $alone = $k + 3 -ge $words.Count -or $words[$k + 3] -match '^[;#})]' -or ($k + 4 -lt $words.Count -and $words[$k + 4] -eq '=')
            if ($alone -and -not $State.Var.ContainsKey($name)) { $State.Var[$name] = Expand-SshVar $State $words[$k + 2] }
            $skip = 1; continue
        }
        if ($x -match '^-oproxy(?:jump|command)[=\s]') { $x = $x.Substring(2); $dashO = $true }
        # The jump host has a port of its own, not the one this command dials.
        if ($dashO -and $x -match '^proxyjump') { continue }
        if ($dashO -and $x -match '^proxycommand\s*=?\s*') { $State.Proxy++; Read-SshLine $State $x.Substring($Matches[0].Length); $State.Proxy--; continue }
        # (set /a does sums: its value is not what is written.)
        if ($x -match '^\$?([A-Za-z_]\w*)=(.*)$' -and -not ($k -gt 0 -and $words[$k - 1] -eq '/a') -and -not $State.Var.ContainsKey($Matches[1])) { $n = $Matches[1]; $State.Var[$n] = Expand-SshVar $State $Matches[2] }
        # An assignment, or --env=…: its value is what is read (the names read below keep theirs).
        while ($x -cnotmatch $SshKnownNames -and -not $SshOption.IsMatch($x) -and $x -match '^(?:--[A-Za-z-]+|\$?[A-Za-z_]\w*)=') {
            if (-not $x.StartsWith('-')) { $assigned = $true }
            $x = $x.Substring($Matches[0].Length)
        }
        $named = $x -cmatch $SshKnownNames -or $SshOption.IsMatch($x) -or ($dashO -and $SshPortAfterO.IsMatch($x))
        # Options inside one word ("-i C:\k -p 24242", "ssh -R …") make it a command, whatever else it looks like.
        if (-not $named -and $x -match '\s-[A-Za-z-]|^-[A-Za-z0-9]+\s') { Read-SshLine $State $x; continue }
        if ($x -match '^[^\s:/@=\\]+@[A-Za-z0-9._:-]+$') { Add-SshFact $State 'dest' $x }
        if ($x -match '^ssh://([^/]+)') {
            $h = $Matches[1]
            if ($h -match '^(.*):([0-9]+)$') { $h = $Matches[1]; Add-SshFact $State 'port' $Matches[2] }
            Add-SshFact $State 'dest' $h
        }
        if ($x -cmatch '^--(identity|known-hosts|server|tcp|forward)(?:=(.*))?$') {
            $read = $true
            $v = $Matches[2]
            if ($null -eq $v) { $v = $nx; if ($nextIsValue) { $skip = 1 } }
            switch ($Matches[1]) {
                'identity' { Add-SshFact $State 'identity' $v }
                'known-hosts' { Add-SshFact $State 'known_hosts_flag' $v }
                'forward' { Add-SshFact $State 'carrier_forward' $(if ($v) { $v } else { '-' }) }
                default { Add-SshFact $State 'server' $v }
            }
        } elseif ($x -cmatch '^-[A-Za-z0-9]') {
            for ($p = 1; $p -lt $x.Length; $p++) {
                $f = [string]$x[$p]
                # No option letter: the value of the one before it (docker -vC:\k:/id_rsa), read as the word it is.
                if ($f -notmatch '[A-Za-z0-9]') { $x = $x.Substring($p); break }
                # ssh's options that take a value.
                if ('BbcDEeFIiJLlmOoPpQRSWw'.IndexOf($f, [StringComparison]::Ordinal) -lt 0) { continue }
                $v = $x.Substring($p + 1)
                # PowerShell's own parameters are words with a dash too: -Timeout is no "-T -i meout" (a key is a path).
                if ($f -ceq 'i' -and $p -gt 1 -and $v -and $v -notmatch '[\\/.~$%:_]') { break }
                if ('ipR'.Contains($f)) {
                    $read = $true
                    if (-not $v) { $v = $nx; if ($nextIsValue) { $skip = 1 } }
                    # A forward that is only a variable nobody set here is one after ssh, not after Get-ChildItem -R.
                    if ($f -ceq 'R') { if (($ssh -and $there -ne 2) -or (Expand-SshVar $State $v) -notmatch $SshOnlyVar) { Add-SshFact $State 'forward' $v } }
                    else { Add-SshFact $State $(if ($f -ceq 'i') { 'identity' } else { 'port' }) $v }
                } elseif ($f -ceq 'J') { if (-not $v) { $skip = 1 }; $x = '' }
                elseif ($v) { $x = $v; $dashO = $f -ceq 'o' }
                break
            }
        }
        $rest = @(); for ($r = $k + 1; $r -lt $words.Count -and $r -le $k + 3; $r++) { $rest += $words[$r] }
        $used = Read-SshOption $State $x $dashO $rest
        if ($used -ge 0) { $read = $true; if ($used) { $skip = $used } }
        elseif ($x -cmatch '^[\[{]?\w*SSH_REMOTE_PORT[=:](.*)$') { $read = $true; Add-SshFact $State 'port' $(if ($Matches[1]) { $Matches[1] } else { $nx }) }
        if ($x -cmatch '^\w*KEY_FILE=(.*)$') { $read = $true; Add-SshFact $State 'identity' $Matches[1] }
        # A mount (docker -v / --volume=, a compose volume): its source, never an environment entry (NAME=…).
        if (-not $assigned -and $x -cmatch '^(.+?):/(id_rsa|known_hosts)(?::|$)') {
            $read = $true
            Add-SshFact $State $(if ($Matches[2] -ceq 'id_rsa') { 'identity' } else { 'known_hosts_mount' }) $Matches[1]
        }
        # Blanks inside and nobody read it: a command in quotes.
        if (-not $read -and $x -match '\S\s+\S') { Read-SshLine $State $x }
    }
}
function Get-SshFacts([string]$Text) {
    $facts = $null
    if ($SshSeen.TryGetValue($Text, [ref]$facts)) { return $facts }
    $state = @{ Facts = (New-Object System.Collections.Generic.List[object]); Var = @{}; Proxy = 0 }
    # The wizard's script expands a key path on the device: what it expands is the path.
    $t = $Text.Replace('[Environment]::ExpandEnvironmentVariables(', '(')
    $buf = ''
    foreach ($line in ($t -split '\r?\n')) {
        if ($line -match '^\s*(?:#|::|@?rem\s)') { continue }
        if ($line -match '(?:\s\\|[`^])$') { $buf += $line.Substring(0, $line.Length - 1); continue }
        if ($line -match ',\s*$|@\([^()]*$' -or ($buf -match '@\([^()]*$' -and $line -notmatch '\)')) { $buf += $line + ' '; continue }
        Read-SshLine $state ($buf + $line); $buf = ''
    }
    if ($buf) { Read-SshLine $state $buf }
    $SshSeen[$Text] = $state.Facts
    return $state.Facts
}
# The values of some kinds of fact in a text.
function Get-SshFact([string]$Text, [string[]]$Kinds) { foreach ($f in (Get-SshFacts $Text)) { if ($Kinds -ccontains $f.Kind) { $f.Value } } }
