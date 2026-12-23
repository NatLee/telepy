# Reads what Telepy sends on stdin to a PowerShell on a Windows device: a line with a length, then exactly that many
# characters of base64. Leaves the decoded bytes in $bytes; input that ends early is an error, never half of it. Put into
# a command by tunnel_service::stdin_base64 (comment lines left out); the Windows lab runs this same file.
#
# Never through [Console]::In or [Console]::OpenStandardInput(): under Windows' sshd they hang for good when the read
# begins before the input is there. .NET Framework first looks whether the pipe holds something and, if not, waits for the
# pipe handle to be signalled (clr!ConsoleStreamHelper::WaitForAvailableConsoleInput), which new data does not do
# (PowerShell#14478). Up to 64 KB fits in the pipe before PowerShell is up, so small input always got through; more was a
# race. ReadFile on the handle itself waits for data as it should. The console's stream is what is left where Add-Type is
# refused (and off Windows, in the tests).
$in = $null
try { Add-Type -Namespace TelepyIo -Name Std -MemberDefinition '[System.Runtime.InteropServices.DllImport("kernel32.dll")] public static extern System.IntPtr GetStdHandle(int n);'; $in = New-Object IO.FileStream((New-Object Microsoft.Win32.SafeHandles.SafeFileHandle([TelepyIo.Std]::GetStdHandle(-10), $false)), [IO.FileAccess]::Read) } catch { $in = [Console]::OpenStandardInput() }
$n = ''; while (($c = $in.ReadByte()) -gt 10) { $n += [char]$c }
if (-not $n) { throw 'no input came' }
$b = New-Object byte[] ([int]$n); $o = 0
while ($o -lt $b.Length) { $r = $in.Read($b, $o, $b.Length - $o); if ($r -le 0) { throw 'the input was cut off' }; $o += $r }
$bytes = [Convert]::FromBase64String([Text.Encoding]::ASCII.GetString($b))
