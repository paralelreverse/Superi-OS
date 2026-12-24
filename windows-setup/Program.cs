using System;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace ProtOS
{
    static class Program
    {
        /// <summary>
        /// Without anything: the window. For tests: /quiet /drive:X /iso:file /room:GB /entry:file, or /quiet /drive:X /undo,
        /// or /quiet /drive:X /look. What happens goes into the file after /log:
        /// </summary>
        [STAThread]
        static int Main(string[] args)
        {
            string After(string flag) => args.Where(a => a.StartsWith(flag + ":", StringComparison.OrdinalIgnoreCase)).Select(a => a.Substring(flag.Length + 1)).FirstOrDefault();
            bool Has(string flag) => args.Contains(flag, StringComparer.OrdinalIgnoreCase);
            var windows = Path.GetPathRoot(Environment.SystemDirectory);
            if (!Has("/quiet"))
            {
                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);
                var window = new Window(After("/drive") ?? windows, After("/show"));
                if (After("/picture") is string file)
                {
                    window.Show();
                    Application.DoEvents();
                    using (var picture = new System.Drawing.Bitmap(window.Width, window.Height))
                    {
                        window.DrawToBitmap(picture, new System.Drawing.Rectangle(0, 0, window.Width, window.Height));
                        picture.Save(file);
                    }
                    return 0;
                }
                Application.Run(window);
                return 0;
            }
            using (var log = new StreamWriter(After("/log") ?? Path.Combine(Path.GetTempPath(), "protos-setup.log")) { AutoFlush = true })
            {
                var last = "";
                var engine = new Engine(After("/drive") ?? windows, (what, part) => { if (what != last) log.WriteLine($"{DateTime.Now:HH:mm:ss} {last = what}"); });
                try
                {
                    if (Has("/undo")) engine.Undo(After("/entry") == null && !Has("/nofirmware"));
                    else if (Has("/look"))
                    {
                        var f = engine.Look();
                        log.WriteLine($"uefi={f.Uefi} gpt={f.Gpt} disk={f.Disk} partition={f.Partition} bus={f.Bus} size={f.Size} free={f.Free} smallest={f.Smallest} cangive={f.CanGive} memory={f.Memory} locked={f.Locked} setup={f.SetupIsThere}");
                    }
                    else engine.Run(After("/iso"), ulong.Parse(After("/room")) * Engine.GB, After("/entry"));
                    return 0;
                }
                catch (Exception e)
                {
                    log.WriteLine("error: " + (e is SetupError ? e.Message : e.ToString()));
                    return 1;
                }
            }
        }
    }
}
