using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace ProtOS
{
    /// <summary>Something the person should read as it is.</summary>
    class SetupError : Exception { public SetupError(string text) : base(text) { } }

    /// <summary>What is known about this PC before anything is changed.</summary>
    class Facts
    {
        public bool Uefi, Gpt, SetupIsThere, Locked, OnBattery;
        public int Disk;
        public uint Partition;
        public string Bus = "";
        public ulong Size, Free, Smallest, Memory;
        /// <summary>The most that Windows can give away while it still has some air.</summary>
        public ulong CanGive => Size > Smallest + Engine.StaysFree ? Math.Min(Size - Smallest - Engine.StaysFree, Free > Engine.StaysFree ? Free - Engine.StaysFree : 0) : 0;
    }

    /// <summary>
    /// Everything that is done to the PC. Windows' own tools make its partition smaller; the installer is written into
    /// a partition of its own at the end of the free room, so ProtOS gets the room in one piece. Until the restart
    /// all of it can be undone, and nothing here ever touches a file of Windows.
    /// </summary>
    class Engine
    {
        public const ulong MB = 1024 * 1024, GB = 1024 * MB;
        public const ulong StaysFree = 15 * GB;
        public const ulong Least = 40 * GB;
        /// <summary>The kind of partition nobody else uses, so that it is found again, here and in ProtOS.</summary>
        public const string Kind = "{50726f74-4f53-4e65-7874-536574757001}";
        const string Folder = @"EFI\ProtOS-Setup";

        readonly string drive;
        readonly Action<string, double> say;

        public Engine(string drive, Action<string, double> say) { this.drive = drive.Substring(0, 1).ToUpperInvariant(); this.say = say; }

        // ------------------------------------------------------------------ Windows' own tools

        static string PowerShell(string script)
        {
            var all = "$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; try {\n" + script + "\n} catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }";
            var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe"),
                "-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand " + Convert.ToBase64String(Encoding.Unicode.GetBytes(all)))
            { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true, StandardOutputEncoding = Encoding.UTF8 };
            using (var p = Process.Start(start))
            {
                var error = p.StandardError.ReadToEndAsync();
                var text = p.StandardOutput.ReadToEnd();
                p.WaitForExit();
                if (p.ExitCode != 0) throw new SetupError("Windows says: " + error.Result.Trim());
                return text.Trim();
            }
        }

        static Dictionary<string, string> Values(string script) =>
            PowerShell(script).Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries)
                .Select(l => l.Split(new[] { '=' }, 2)).Where(l => l.Length == 2).ToDictionary(l => l[0].Trim(), l => l[1].Trim());

        static ulong Number(Dictionary<string, string> all, string key) =>
            all.TryGetValue(key, out var v) && ulong.TryParse(v, NumberStyles.Integer, CultureInfo.InvariantCulture, out var n) ? n : 0;

        public Facts Look()
        {
            var v = Values($@"
$p = Get-Partition -DriveLetter {drive}; $d = $p | Get-Disk; $s = $p | Get-PartitionSupportedSize; $f = Get-Volume -DriveLetter {drive}
""disk=$($d.Number)""; ""part=$($p.PartitionNumber)""; ""style=$($d.PartitionStyle)""; ""bus=$($d.BusType)""
""size=$($p.Size)""; ""free=$($f.SizeRemaining)""; ""smallest=$($s.SizeMin)""
""memory=$((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory)""
""setup=$(@(Get-Partition -DiskNumber $d.Number | Where-Object GptType -eq '{Kind}').Count)""
$lock = $null; try {{ $lock = Get-CimInstance -Namespace root/cimv2/Security/MicrosoftVolumeEncryption -ClassName Win32_EncryptableVolume -Filter ""DriveLetter='{drive}:'"" }} catch {{}}
if ($lock) {{ ""lock=$(($lock | Invoke-CimMethod -MethodName GetConversionStatus).ConversionStatus)"" }} else {{ 'lock=0' }}");
            return new Facts
            {
                Uefi = Firmware.IsUefi(),
                Gpt = v["style"] == "GPT",
                Bus = v["bus"],
                Disk = (int)Number(v, "disk"),
                Partition = (uint)Number(v, "part"),
                Size = Number(v, "size"),
                Free = Number(v, "free"),
                Smallest = Number(v, "smallest"),
                Memory = Number(v, "memory"),
                SetupIsThere = Number(v, "setup") > 0,
                Locked = Number(v, "lock") > 0,
                OnBattery = System.Windows.Forms.SystemInformation.PowerStatus.PowerLineStatus == System.Windows.Forms.PowerLineStatus.Offline,
            };
        }

        /// <summary>Is that file a ProtOS ISO, and is all of it there?</summary>
        public static void CheckIso(string file)
        {
            var head = new byte[2048];
            using (var f = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                f.Position = 16 * 2048;
                if (f.Read(head, 0, head.Length) != head.Length || Encoding.ASCII.GetString(head, 1, 5) != "CD001" || !Encoding.ASCII.GetString(head, 40, 32).StartsWith("PROTOS"))
                    throw new SetupError("This file is not a ProtOS ISO.");
                if (f.Length < BitConverter.ToUInt32(head, 80) * 2048L)
                    throw new SetupError("This ISO is not complete. Download it again.");
            }
        }

        static ulong RoundUp(ulong bytes) => (bytes + MB - 1) / MB * MB;

        /// <param name="room">How much ProtOS gets, without the installer.</param>
        /// <param name="entryFile">For tests: the entry of the start list goes into this file and not into the PC.</param>
        public void Run(string iso, ulong room, string entryFile = null)
        {
            say("Checking the PC", 0);
            CheckIso(iso);
            var facts = Look();
            var size = RoundUp((ulong)new FileInfo(iso).Length);
            if (!facts.Uefi && entryFile == null || !facts.Gpt) throw new SetupError("This PC starts in an older way (BIOS). Start from a USB stick instead.");
            if (facts.SetupIsThere) throw new SetupError("The installer is already on this PC. Undo that first.");
            if (room < Least) throw new SetupError("ProtOS needs at least 40 GB.");
            room = room / MB * MB;
            if (room + size > facts.CanGive) throw new SetupError("Windows does not have that much room to give away.");

            // Otherwise Windows only pauses at "Shut down", and ProtOS could not read its newest files.
            if (entryFile == null)
                Microsoft.Win32.Registry.SetValue(@"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled", 0);

            say("Making room. Windows keeps all its files", 0.02);
            PowerShell($"Resize-Partition -DriveLetter {drive} -Size {(facts.Size - room - size) / MB * MB}");
            try
            {
                var v = Values($@"
$c = Get-Partition -DriveLetter {drive}; $after = $c.Offset + $c.Size
$next = Get-Partition -DiskNumber {facts.Disk} | Where-Object Offset -ge $after | Sort-Object Offset | Select-Object -First 1
$end = if ($next) {{ $next.Offset }} else {{ (Get-Disk -Number {facts.Disk}).Size - 2MB }}
$at = [math]::Floor(($end - {size}) / 1MB) * 1MB
$new = New-Partition -DiskNumber {facts.Disk} -Offset $at -Size {size} -GptType '{Kind}'
""offset=$($new.Offset)""; ""size=$($new.Size)""
$e = Get-Partition -DiskNumber {facts.Disk} | Where-Object GptType -eq '{{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}}' | Select-Object -First 1
""path=$(@($e.AccessPaths | Where-Object {{ $_ -like '\\?\Volume*' }})[0])""
""number=$($e.PartitionNumber)""; ""start=$($e.Offset)""; ""length=$($e.Size)""; ""guid=$($e.Guid)""; ""sector=$((Get-Disk -Number {facts.Disk}).LogicalSectorSize)""");
                if (Number(v, "size") < size || !v["path"].StartsWith(@"\\?\Volume")) throw new SetupError("The start partition of this PC was not found.");

                Copy(iso, facts.Disk, (long)Number(v, "offset"), (long)size);
                say("Preparing the next start", 0.97);
                StartFiles(iso, v["path"]);
                var entry = Entry(v);
                if (entryFile != null) File.WriteAllBytes(entryFile, entry);
                else Firmware.StartNext(entry);
            }
            catch
            {
                // Windows gets its room back, whatever went wrong.
                try { Undo(entryFile == null); } catch (SetupError) { }
                throw;
            }
            say("Everything is ready", 1);
        }

        static byte[] Entry(Dictionary<string, string> v)
        {
            var sector = Math.Max(Number(v, "sector"), 512);
            return Firmware.Entry((uint)Number(v, "number"), Number(v, "start") / sector, Number(v, "length") / sector, new Guid(v["guid"]), "\\" + Folder + "\\shimx64.efi");
        }

        /// <summary>The installer is on the disk already, but the PC has started Windows since.</summary>
        public void StartAgain() => Firmware.StartNext(Entry(Values($@"
$d = (Get-Partition -DriveLetter {drive}).DiskNumber
$e = Get-Partition -DiskNumber $d | Where-Object GptType -eq '{{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}}' | Select-Object -First 1
""number=$($e.PartitionNumber)""; ""start=$($e.Offset)""; ""length=$($e.Size)""; ""guid=$($e.Guid)""; ""sector=$((Get-Disk -Number $d).LogicalSectorSize)""")));

        public void Undo(bool firmware = true)
        {
            say("Giving the room back to Windows", 0);
            PowerShell($@"
$c = Get-Partition -DriveLetter {drive}
Get-Partition -DiskNumber $c.DiskNumber | Where-Object GptType -eq '{Kind}' | Remove-Partition -Confirm:$false
$most = ($c | Get-PartitionSupportedSize).SizeMax
if ($most - (Get-Partition -DriveLetter {drive}).Size -gt 1MB) {{ Resize-Partition -DriveLetter {drive} -Size $most }}
$e = Get-Partition -DiskNumber $c.DiskNumber | Where-Object GptType -eq '{{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}}' | Select-Object -First 1
$at = @($e.AccessPaths | Where-Object {{ $_ -like '\\?\Volume*' }})[0] + '{Folder}'
if ([IO.Directory]::Exists($at)) {{ [IO.Directory]::Delete($at, $true) }}");
            if (firmware) Firmware.Forget();
            say("Everything is as before", 1);
        }

        // ------------------------------------------------------------------ the installer on the disk

        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint how, uint flags, IntPtr template);

        static FileStream OpenDisk(int disk, bool write)
        {
            const uint read = 0x80000000, writing = 0x40000000, share = 3, existing = 3, unbuffered = 0x20000000, through = 0x80000000;
            var h = CreateFileW($@"\\.\PhysicalDrive{disk}", read | (write ? writing : 0), share, IntPtr.Zero, existing, write ? unbuffered | through : unbuffered, IntPtr.Zero);
            if (h.IsInvalid) throw new SetupError("The disk cannot be opened: " + new System.ComponentModel.Win32Exception().Message);
            // The stream passes every block on as it is: the pieces are larger than its own buffer.
            return new FileStream(h, write ? FileAccess.ReadWrite : FileAccess.Read, 4096);
        }

        /// <summary>Writes the ISO into its partition, reads it back and compares.</summary>
        void Copy(string iso, int disk, long at, long size)
        {
            const int piece = 4 * 1024 * 1024;
            var memory = new byte[piece];
            byte[] wanted, found;
            using (var hash = SHA256.Create())
            using (var from = new FileStream(iso, FileMode.Open, FileAccess.Read, FileShare.Read, 1 << 20, FileOptions.SequentialScan))
            using (var to = OpenDisk(disk, true))
            {
                to.Position = at;
                for (long done = 0; done < size;)
                {
                    var part = (int)Math.Min(piece, size - done);
                    Array.Clear(memory, 0, part);
                    for (int n = 0, got; n < part && (got = from.Read(memory, n, part - n)) > 0; n += got) { }
                    to.Write(memory, 0, part);
                    hash.TransformBlock(memory, 0, part, null, 0);
                    done += part;
                    say("Putting the installer on the disk", 0.05 + 0.6 * done / size);
                }
                to.Flush(true);
                hash.TransformFinalBlock(memory, 0, 0);
                wanted = hash.Hash;
            }
            using (var hash = SHA256.Create())
            using (var from = OpenDisk(disk, false))
            {
                from.Position = at;
                for (long done = 0; done < size;)
                {
                    var part = (int)Math.Min(piece, size - done);
                    for (int n = 0, got; n < part; n += got)
                        if ((got = from.Read(memory, n, part - n)) <= 0) throw new SetupError("The disk could not be read.");
                    hash.TransformBlock(memory, 0, part, null, 0);
                    done += part;
                    say("Checking every byte of it", 0.65 + 0.3 * done / size);
                }
                hash.TransformFinalBlock(memory, 0, 0);
                found = hash.Hash;
            }
            if (!wanted.SequenceEqual(found)) throw new SetupError("The disk did not keep what was written. It may be failing: make a copy of your files soon.");
        }

        /// <summary>The PC cannot start from an ISO in a partition by itself, but its own start partition can hold the first step.</summary>
        void StartFiles(string iso, string start)
        {
            var quoted = "'" + iso.Replace("'", "''") + "'";
            PowerShell($@"
$i = Mount-DiskImage -ImagePath {quoted} -StorageType ISO -Access ReadOnly -PassThru
try {{
  $letter = ($i | Get-Volume).DriveLetter
  if (-not $letter) {{ throw 'The ISO cannot be opened.' }}
  $to = '{start}{Folder}'
  [void][IO.Directory]::CreateDirectory($to)
  $names = @{{ 'BOOTX64.EFI' = 'shimx64.efi'; 'grubx64.efi' = 'grubx64.efi'; 'mmx64.efi' = 'mmx64.efi' }}
  foreach ($n in $names.Keys) {{ [IO.File]::WriteAllBytes(""$to\$($names[$n])"", [IO.File]::ReadAllBytes(""${{letter}}:\EFI\BOOT\$n"")) }}
  $menu = [IO.File]::ReadAllText(""${{letter}}:\EFI\BOOT\grub.cfg"")
  $menu = $menu.Replace('set timeout=8', 'set timeout=3').Replace('rd.live.image', 'rd.live.image protos.setup=1').Replace('Check this USB stick', 'Check the installer')
  [IO.File]::WriteAllText(""$to\grub.cfg"", $menu)
}} finally {{ [void](Dismount-DiskImage -ImagePath {quoted}) }}");
        }
    }
}
