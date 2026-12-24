using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace ProtOS
{
    /// <summary>The start list that the PC keeps itself (UEFI variables).</summary>
    static class Firmware
    {
        const string Global = "{8be4df61-93ca-11d2-aa0d-00e098032b8c}";
        const string Name = "ProtOS Setup";
        const int NotFound = 203;

        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern uint GetFirmwareEnvironmentVariableW(string name, string guid, byte[] buffer, uint size);
        [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern bool SetFirmwareEnvironmentVariableW(string name, string guid, byte[] value, uint size);
        [DllImport("kernel32.dll", SetLastError = true)]
        static extern bool GetFirmwareType(out uint type);

        [StructLayout(LayoutKind.Sequential, Pack = 1)]
        struct Privilege { public int Count; public long Luid; public int Attributes; }
        [DllImport("advapi32.dll", SetLastError = true)]
        static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
        [DllImport("advapi32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        static extern bool LookupPrivilegeValueW(string system, string name, out long luid);
        [DllImport("advapi32.dll", SetLastError = true)]
        static extern bool AdjustTokenPrivileges(IntPtr token, bool none, ref Privilege state, int length, IntPtr before, IntPtr size);
        [DllImport("kernel32.dll")]
        static extern IntPtr GetCurrentProcess();

        public static bool IsUefi() => GetFirmwareType(out var type) && type == 2;

        static void Allow()
        {
            const uint adjustAndQuery = 0x28;
            var wanted = new Privilege { Count = 1, Attributes = 2 };
            if (!OpenProcessToken(GetCurrentProcess(), adjustAndQuery, out var token)
                || !LookupPrivilegeValueW(null, "SeSystemEnvironmentPrivilege", out wanted.Luid)
                || !AdjustTokenPrivileges(token, false, ref wanted, 0, IntPtr.Zero, IntPtr.Zero)
                || Marshal.GetLastWin32Error() != 0)
                throw new SetupError("Windows does not allow changing what starts next.");
        }

        static byte[] Read(string name)
        {
            var buffer = new byte[4096];
            var length = GetFirmwareEnvironmentVariableW(name, Global, buffer, (uint)buffer.Length);
            if (length == 0)
            {
                if (Marshal.GetLastWin32Error() == NotFound) return null;
                throw new SetupError("The start list of this PC cannot be read.");
            }
            Array.Resize(ref buffer, (int)length);
            return buffer;
        }

        static void Write(string name, byte[] value)
        {
            // Deleting what is not there is fine.
            if (!SetFirmwareEnvironmentVariableW(name, Global, value, (uint)(value?.Length ?? 0)) && value != null)
                throw new SetupError("The PC does not accept a new entry in its start list. Start from a USB stick instead.");
        }

        static bool IsOurs(byte[] option)
        {
            var text = Encoding.Unicode.GetBytes(Name + "\0");
            if (option == null || option.Length < 6 + text.Length) return false;
            for (var i = 0; i < text.Length; i++) if (option[6 + i] != text[i]) return false;
            return true;
        }

        /// <summary>An entry of the start list that leads to <paramref name="file"/> on that partition.</summary>
        public static byte[] Entry(uint number, ulong start, ulong length, Guid partition, string file)
        {
            var path = new MemoryStream();
            var p = new BinaryWriter(path);
            p.Write(new byte[] { 4, 1, 42, 0 });              // "on this partition"
            p.Write(number); p.Write(start); p.Write(length);
            p.Write(partition.ToByteArray());
            p.Write(new byte[] { 2, 2 });                     // GPT, known by its GUID
            var name = Encoding.Unicode.GetBytes(file + "\0");
            p.Write(new byte[] { 4, 4 }); p.Write((ushort)(4 + name.Length)); p.Write(name);
            p.Write(new byte[] { 0x7f, 0xff, 4, 0 });
            var all = new MemoryStream();
            var a = new BinaryWriter(all);
            a.Write(1u);                                      // active
            a.Write((ushort)path.Length);
            a.Write(Encoding.Unicode.GetBytes(Name + "\0"));
            a.Write(path.ToArray());
            return all.ToArray();
        }

        /// <summary>The next start, and only that one, goes there.</summary>
        public static void StartNext(byte[] entry)
        {
            Allow();
            foreach (var n in Numbers())
            {
                var there = Read($"Boot{n:X4}");
                if (there != null && !IsOurs(there)) continue;
                Write($"Boot{n:X4}", entry);
                Write("BootNext", BitConverter.GetBytes((ushort)n));
                return;
            }
        }

        public static void Forget()
        {
            Allow();
            foreach (var n in Numbers())
            {
                if (!IsOurs(Read($"Boot{n:X4}"))) continue;
                Write($"Boot{n:X4}", null);
                var next = Read("BootNext");
                if (next != null && next.Length == 2 && BitConverter.ToUInt16(next, 0) == n) Write("BootNext", null);
            }
        }

        static IEnumerable<int> Numbers()
        {
            for (var n = 0x50; n < 0x80; n++) yield return n;
        }
    }
}
