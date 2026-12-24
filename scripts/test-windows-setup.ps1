# test-windows-setup.ps1 <ProtOS-Setup.exe> <iso>: lets ProtOS Setup do its work on a virtual disk that is laid out
# like that of a PC with Windows. Leaves pc.vhdx and entry.bin (what the PC would start next) for the virtual PC.
param([string]$Exe, [string]$Iso)
$ErrorActionPreference = 'Stop'; $script:bad = 0
$Exe = (Resolve-Path $Exe).Path; $Iso = (Resolve-Path $Iso).Path; $here = (Get-Location).Path; $disk = "$here\pc.vhdx"
function Ok($what, $yes) { if ($yes) { "ok    $what" } else { "FAIL  $what"; $script:bad = 1 } }
function Setup {
    $p = Start-Process -FilePath $Exe -ArgumentList (@('/quiet', '/drive:P', "/log:$here\log.txt") + $args) -Wait -PassThru
    $script:said = (Get-Content "$here\log.txt" -Raw -ErrorAction SilentlyContinue); Write-Host "   $($args -join ' ') -> $($p.ExitCode)`n$said"; $p.ExitCode
}
function Layout { Get-Partition -DiskNumber $n | Sort-Object Offset | ForEach-Object { "$($_.PartitionNumber) $($_.Offset) $($_.Size) $($_.GptType)" } }
function Files { (Get-ChildItem P:\Users -Recurse -File | Get-FileHash | ForEach-Object { "$($_.Path) $($_.Hash)" }) -join "`n" }

foreach ($page in 'check', 'trouble', 'room', 'work', 'ready', 'problem') { Start-Process $Exe -ArgumentList "/show:$page", "/picture:$here\setup-$page.png" -Wait }
Ok 'the window draws all its pages' ((Get-ChildItem setup-*.png).Count -eq 6)

"create vdisk file=`"$disk`" maximum=92160 type=expandable`nselect vdisk file=`"$disk`"`nattach vdisk`nconvert gpt`nselect partition 1`ndelete partition override`ncreate partition efi size=100`nformat quick fs=fat32 label=SYSTEM`ncreate partition msr size=16`ncreate partition primary size=91300`nformat quick fs=ntfs label=Windows`nassign letter=P`ncreate partition primary size=600`nset id=de94bba4-06d1-4d40-a16a-bfd50179d6ac" | Set-Content dp.txt -Encoding ascii
diskpart /s dp.txt | Out-Host
$n = (Get-Partition -DriveLetter P).DiskNumber
New-Item -ItemType Directory P:\Users\Anna\Documents, P:\Users\Anna\Pictures, 'P:\Users\Old account\Documents', P:\Windows\System32\config -Force | Out-Null
# The registry, so that "From Windows" can move everything over and delete this Windows later.
$anna = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\S-1-5-21-1-2-3-1001'
New-Item -Force $anna | Out-Null; Set-ItemProperty $anna ProfileImagePath 'C:\Users\Anna' -Type ExpandString
reg save HKLM\SOFTWARE P:\Windows\System32\config\SOFTWARE /y; reg save HKLM\SYSTEM P:\Windows\System32\config\SYSTEM /y; reg save HKCU P:\Users\Anna\NTUSER.DAT /y
Set-Content P:\Users\Anna\Documents\letter.txt 'Dear Bob'; Set-Content 'P:\Users\Old account\Documents\memo.txt' 'do not lose this'
$random = New-Object byte[] 50MB; $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
foreach ($i in 1..20) { $rng.GetBytes($random); [IO.File]::WriteAllBytes("P:\Users\Anna\Pictures\$i.jpg", $random) }
$files = Files; $before = Layout; $before

Ok 'it looks at the PC' ((Setup /look) -eq 0 -and $said -match 'gpt=True' -and $said -match 'setup=False')
Ok 'it refuses to take more than there is' ((Setup "/iso:$Iso" /room:300 "/entry:$here\entry.bin") -ne 0)
Set-Content wrong.iso ('x' * 100000)
Ok 'it refuses another file' ((Setup "/iso:$here\wrong.iso" /room:45 "/entry:$here\entry.bin") -ne 0 -and $said -match 'not a ProtOS ISO')
$part = [IO.File]::OpenRead($Iso); $half = New-Object byte[] 100MB; [void]$part.Read($half, 0, $half.Length); $part.Close(); [IO.File]::WriteAllBytes("$here\half.iso", $half)
Ok 'it refuses half an ISO' ((Setup "/iso:$here\half.iso" /room:45 "/entry:$here\entry.bin") -ne 0 -and $said -match 'not complete')
Ok 'after all that the disk is as before' (((Layout) -join '|') -eq ($before -join '|'))

$t = Get-Date
Ok 'it makes room and copies the installer' ((Setup "/iso:$Iso" /room:45 "/entry:$here\entry.bin") -eq 0)
"   that took $([int]((Get-Date) - $t).TotalSeconds) s"; Layout
Ok 'a second time it says that the installer is there' ((Setup "/iso:$Iso" /room:45 "/entry:$here\entry.bin") -ne 0 -and $said -match 'already')
Ok 'the files of Windows are untouched' ((Files) -eq $files)
Ok 'the disk of Windows is healthy' ((Repair-Volume -DriveLetter P -Scan) -eq 'NoErrorsFound')
Ok 'undo works' ((Setup /undo /nofirmware) -eq 0)
Layout
Ok 'Windows has its room back' ([math]::Abs((Get-Partition -DriveLetter P).Size - [long]($before[2] -split ' ')[2]) -lt 2MB -and (Layout).Count -eq 4)
Ok 'the files are still untouched' ((Files) -eq $files)
Ok 'and it works again after that' ((Setup "/iso:$Iso" /room:45 "/entry:$here\entry.bin") -eq 0)
$esp = Get-Partition -DiskNumber $n | Where-Object GptType -eq '{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}'
$to = @($esp.AccessPaths | Where-Object { $_ -like '\\?\Volume*' })[0] + 'EFI\ProtOS-Setup'
[IO.Directory]::GetFiles($to); [IO.File]::ReadAllText("$to\grub.cfg")
Ok 'the first step is on the start partition' ([IO.Directory]::GetFiles($to).Count -eq 4 -and [IO.File]::ReadAllText("$to\grub.cfg") -match 'protos.setup=1')
"select vdisk file=`"$disk`"`ndetach vdisk" | Set-Content dp.txt -Encoding ascii; diskpart /s dp.txt | Out-Host
Get-Item $disk, entry.bin | Format-Table Name, Length
exit $script:bad
