# Runs on a real Windows (GitHub's) and makes a small disk of it for the tests of ultima-port: the real
# registry, some real programs, the names of all others, and files as people have them.
# make-test-windows.ps1 <file.vhdx>
$ErrorActionPreference = 'Stop'
$disk = $args[0]
choco install -y --no-progress notepadplusplus winmerge sumatrapdf putty.install | Select-Object -Last 8

# A person with settings, Documents in OneDrive, and a program that was only unpacked.
$me = $env:USERPROFILE
New-Item -Force -ItemType Directory "$me\OneDrive\Documents\Letters", "$me\Documents", "$me\Pictures", "$me\Music", "$me\My novel", "$me\Tools\Tiny", 'C:\Projects\Boat', 'C:\ProgramData\Notepad++' | Out-Null
Set-Content "$me\OneDrive\Documents\Letters\to Anna.txt" 'Dear Anna'
Set-Content "$me\OneDrive\Documents\only online.txt" 'this content is not on the disk'
Set-Content "$me\Documents\left behind.txt" 'from before OneDrive'
Set-Content "$me\Pictures\Žofia na pláži.jpg" 'a picture'
Set-Content "$me\My novel\chapter 1.txt" 'It was a dark night'
Set-Content 'C:\Projects\Boat\plan.txt' 'one mast'
$folders = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders'
Set-ItemProperty $folders Personal '%USERPROFILE%\OneDrive\Documents' -Type ExpandString
New-Item -Force 'HKCU:\Software\Thingamahoochie\WinMerge\Settings' | Out-Null
Set-ItemProperty 'HKCU:\Software\Thingamahoochie\WinMerge\Settings' ProtOSTest 'taken along'
New-Item -Force -ItemType Directory "$env:APPDATA\Notepad++" | Out-Null
Set-Content "$env:APPDATA\Notepad++\from-anna.txt" 'settings of Notepad++'
Copy-Item (Get-ChildItem 'C:\Program Files\PuTTY\putty.exe') "$me\Tools\Tiny\tiny.exe"
$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut("$me\Desktop\Tiny tool.lnk"); $link.TargetPath = "$me\Tools\Tiny\tiny.exe"; $link.Save()

@"
create vdisk file="$disk" maximum=6000 type=expandable
attach vdisk
create partition primary
format fs=ntfs quick label=Windows
assign letter=W
"@ | Set-Content $env:TEMP\disk.txt
diskpart /s $env:TEMP\disk.txt | Select-Object -Last 3

$config = 'W:\Windows\System32\config'
$home2 = "W:\Users\$env:USERNAME"
New-Item -Force -ItemType Directory $config, $home2 | Out-Null
reg save HKLM\SOFTWARE "$config\SOFTWARE" /y; reg save HKLM\SYSTEM "$config\SYSTEM" /y; reg save HKCU "$home2\NTUSER.DAT" /y

function Copy-All($from, $to, $more) { robocopy $from $to /E /XJ /R:0 /W:0 /NFL /NDL /NJH /NJS @more | Out-Null }
# Of the other programs only the names: they are many gigabytes.
foreach ($p in 'Program Files', 'Program Files (x86)') { robocopy "C:\$p" "W:\$p" *.exe /S /LEV:4 /CREATE /XJ /R:0 /W:0 /NFL /NDL /NJH /NJS | Out-Null }
foreach ($p in 'Notepad++', 'WinMerge', 'PuTTY') { Copy-All "C:\Program Files\$p" "W:\Program Files\$p" @('/IS') }
foreach ($p in 'ProgramData\Microsoft\Windows\Start Menu', 'ProgramData\Notepad++', 'Projects', 'Users\Public') { Copy-All "C:\$p" "W:\$p" @() }
foreach ($p in 'OneDrive', 'Documents', 'Pictures', 'Music', 'My novel', 'Tools', 'Desktop', 'AppData\Roaming\Notepad++', 'AppData\Roaming\Microsoft\Windows\Start Menu', 'AppData\Local\SumatraPDF') {
  if (Test-Path "$me\$p") { Copy-All "$me\$p" "$home2\$p" @() }
}
# As Windows has them: a link from the old name, and a file that is only in the cloud.
cmd /c mklink /J "$home2\Documents\My Pictures" "$home2\Pictures"
attrib +O "$home2\OneDrive\Documents\only online.txt"
attrib "$home2\OneDrive\Documents\only online.txt"
Get-ChildItem 'W:\Program Files' | Select-Object -ExpandProperty Name
"select vdisk file=`"$disk`"`ndetach vdisk" | Set-Content $env:TEMP\disk.txt
diskpart /s $env:TEMP\disk.txt | Select-Object -Last 2
Get-Item $disk | Select-Object Length
exit 0
