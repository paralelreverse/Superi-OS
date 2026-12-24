using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace ProtOS
{
    /// <summary>The window: look at the PC, choose the room, copy, restart.</summary>
    class Window : Form
    {
        static readonly Color Back = Color.FromArgb(0x1b, 0x1a, 0x18), Card = Color.FromArgb(0x29, 0x28, 0x25), Gold = Color.FromArgb(0xd4, 0xa8, 0x53);
        static readonly Color Bright = Color.FromArgb(0xf2, 0xf0, 0xea), Quiet = Color.FromArgb(0xb0, 0xab, 0xa0), Alarm = Color.FromArgb(0xf0, 0x8a, 0x6c);

        readonly string drive;
        readonly FlowLayoutPanel page;
        readonly FlowLayoutPanel foot;
        Facts facts;
        string iso;
        ulong room;
        bool working;
        Bar bar;
        Label step;

        public Window(string drive, string show)
        {
            this.drive = drive;
            Text = "ProtOS Setup";
            Font = new Font("Segoe UI", 10f);
            AutoScaleMode = AutoScaleMode.Dpi;
            BackColor = Back;
            ForeColor = Bright;
            ClientSize = new Size(720, 560);
            FormBorderStyle = FormBorderStyle.FixedSingle;
            MaximizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            try { Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath); } catch (Exception) { }
            foot = new FlowLayoutPanel { Dock = DockStyle.Bottom, Height = 68, FlowDirection = FlowDirection.RightToLeft, Padding = new Padding(24, 12, 24, 12) };
            page = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true, Padding = new Padding(28, 22, 28, 8) };
            Controls.Add(page);
            Controls.Add(foot);
            FormClosing += (s, e) =>
            {
                if (!working) return;
                e.Cancel = true;
                MessageBox.Show(this, "ProtOS Setup is changing the disk. Please wait until it is done.", Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
            };
            if (show != null) { Example(show); return; }
            Start("Looking at this PC…");
            Shown += async (s, e) => await Look();
        }

        // ---------------------------------------------------------------- pieces

        int Wide => ClientSize.Width - 76;

        Label Words(string text, Color color, float size = 10f, bool bold = false) => new Label
        {
            Text = text, ForeColor = color, AutoSize = true, MaximumSize = new Size(Wide, 0), Margin = new Padding(0, 0, 0, 8), UseMnemonic = false,
            Font = new Font(bold ? "Segoe UI Semibold" : "Segoe UI", size),
        };

        Button Push(string text, Action what, bool main = false)
        {
            var b = new Button
            {
                Text = text, AutoSize = true, MinimumSize = new Size(120, 40), Padding = new Padding(14, 2, 14, 2), FlatStyle = FlatStyle.Flat, UseMnemonic = false, Margin = new Padding(8, 0, 0, 0),
                BackColor = main ? Gold : Card, ForeColor = main ? Back : Bright, Font = new Font(main ? "Segoe UI Semibold" : "Segoe UI", 10f),
            };
            b.FlatAppearance.BorderSize = 0;
            b.Click += (s, e) => what();
            return b;
        }

        void Fresh(string title, string below)
        {
            page.SuspendLayout();
            page.Controls.Clear();
            foot.Controls.Clear();
            page.Controls.Add(Words(title, Bright, 20f, true));
            if (below != null) page.Controls.Add(Words(below, Quiet));
        }

        void Done() => page.ResumeLayout();

        /// <summary>One thing about the PC, with a sign in front.</summary>
        void Row(char sign, string title, string below)
        {
            var row = new TableLayoutPanel { AutoSize = true, ColumnCount = 2, BackColor = Card, Margin = new Padding(0, 0, 0, 8), Padding = new Padding(12, 9, 12, 5), MinimumSize = new Size(Wide, 0), MaximumSize = new Size(Wide, 0) };
            row.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 34));
            row.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            row.Controls.Add(new Label { Text = sign.ToString(), AutoSize = true, ForeColor = sign == '✓' || char.IsDigit(sign) ? Gold : Alarm, Font = new Font("Segoe UI Symbol", 12f) }, 0, 0);
            var words = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Margin = new Padding(0) };
            foreach (var l in new[] { Words(title, Bright, 10.5f, true), below == null ? null : Words(below, Quiet, 9.5f) }.Where(l => l != null))
            {
                l.MaximumSize = new Size(Wide - 70, 0);
                l.Margin = new Padding(0, 0, 0, 3);
                words.Controls.Add(l);
            }
            row.Controls.Add(words, 1, 0);
            page.Controls.Add(row);
        }

        static string Size_(ulong bytes) => bytes >= 10 * Engine.GB ? $"{bytes / Engine.GB} GB" : $"{bytes / (double)Engine.GB:0.0} GB";

        // ----------------------------------------------------------------- pages

        void Start(string text)
        {
            Fresh("ProtOS Setup", text);
            Done();
        }

        async Task Look()
        {
            try
            {
                facts = await Task.Run(() => new Engine(drive, (a, b) => { }).Look());
                iso = Nearby();
                if (facts.SetupIsThere) Again(); else Check();
            }
            catch (Exception e) { Problem(e); }
        }

        /// <summary>The ISO usually lies next to this program or in Downloads.</summary>
        static string Nearby()
        {
            var places = new[] { Path.GetDirectoryName(Application.ExecutablePath), Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Downloads") };
            foreach (var file in places.Where(Directory.Exists).SelectMany(p => Directory.EnumerateFiles(p, "protos*.iso")).OrderByDescending(File.GetLastWriteTimeUtc))
            {
                try { Engine.CheckIso(file); return file; } catch (Exception) { }
            }
            return null;
        }

        void Check()
        {
            Fresh("Install ProtOS next to Windows", "No USB stick is needed. Windows and all your files stay, and you choose at every start what you want to use.");
            var fits = facts.Uefi && facts.Gpt;
            var needs = Engine.Least + 8 * Engine.GB;
            var enough = facts.CanGive >= needs;
            Row(fits ? '✓' : '✕', fits ? "This PC can start ProtOS" : "This PC starts in an older way (BIOS)", fits ? null : "Setup cannot do it from Windows here. Put ProtOS on a USB stick and start the PC from it.");
            Row(enough ? '✓' : '✕', enough ? $"Windows can give away {Size_(facts.CanGive)}" : "There is not enough free room",
                enough ? null : $"ProtOS needs {Size_(needs)}, and Windows can only give away {Size_(facts.CanGive)}. Delete large files or empty the Recycle Bin, then try again.");
            if (facts.Memory < 3500 * Engine.MB) Row('!', "This PC has little memory", $"It has {Size_(facts.Memory)}. ProtOS works best with 4 GB or more.");
            if (facts.OnBattery) Row('!', "This PC runs on its battery", "Plug it in before you go on.");
            if (facts.Locked)
                Row('!', "Windows is locked with BitLocker", "ProtOS can be installed, but it cannot open your files and programs in Windows until you turn BitLocker off. Search for \"Manage BitLocker\" in Windows. Write down the recovery key before you change anything.");
            Row(iso != null ? '✓' : '!', iso != null ? "The ProtOS file is here" : "The ProtOS file is missing", iso ?? "Download the ProtOS ISO and choose it here.");
            foot.Controls.Add(Push("Next", Room, true));
            foot.Controls[0].Enabled = fits && enough && iso != null;
            foot.Controls.Add(Push(iso == null ? "Choose the file" : "Choose another file", Choose));
            Done();
        }

        void Choose()
        {
            using (var d = new OpenFileDialog { Filter = "ProtOS (*.iso)|*.iso", Title = "Choose the ProtOS file" })
            {
                if (d.ShowDialog(this) != DialogResult.OK) return;
                try { Engine.CheckIso(d.FileName); iso = d.FileName; Check(); }
                catch (Exception e) { MessageBox.Show(this, e is SetupError ? e.Message : "This file cannot be opened.", Text, MessageBoxButtons.OK, MessageBoxIcon.Warning); }
            }
        }

        void Room()
        {
            var installer = iso != null && File.Exists(iso) ? (ulong)new FileInfo(iso).Length + Engine.GB : 8 * Engine.GB;
            var most = (int)((facts.CanGive - Math.Min(installer, facts.CanGive)) / Engine.GB);
            var least = (int)(Engine.Least / Engine.GB);
            most = Math.Max(most, least);
            var used = facts.Size - facts.Free;
            Fresh("How much room does ProtOS get?", "If you want to move all your files over later, ProtOS needs more room than Windows uses now.");
            var picture = new Split { Size = new Size(Wide, 64), Margin = new Padding(0, 14, 0, 6) };
            var words = Words("", Bright, 11f);
            var slider = new TrackBar { Minimum = least, Maximum = most, TickStyle = TickStyle.None, Size = new Size(Wide, 40), LargeChange = 10, BackColor = Back };
            var hint = Words("", Quiet);
            void Show_()
            {
                room = (ulong)slider.Value * Engine.GB;
                picture.Set((double)room / facts.Size);
                words.Text = $"ProtOS {slider.Value} GB      Windows {Size_(facts.Size - room - installer)}, of which {Size_(facts.Free - Math.Min(facts.Free, room + installer))} stay free";
                hint.Text = room > used ? $"Windows uses {Size_(used)} now. Everything would fit into ProtOS later." : $"Windows uses {Size_(used)} now. That is more than ProtOS gets, so not everything can move over later.";
            }
            slider.ValueChanged += (s, e) => Show_();
            slider.Value = Math.Max(least, Math.Min(most, Math.Max((int)(used / Engine.GB) + 30, (least + most) / 2)));
            Show_();
            page.Controls.AddRange(new Control[] { picture, words, slider, hint });
            page.Controls.Add(Words("A copy of your most important files on a USB drive is always a good idea before a disk is changed.", Quiet));
            foot.Controls.Add(Push("Make room and copy", async () => await Work(), true));
            foot.Controls.Add(Push("Back", Check));
            Done();
        }

        void Progress(string title)
        {
            Fresh(title, "You can go on using Windows, but do not switch the PC off.");
            step = Words("Starting", Bright, 11f);
            bar = new Bar { Size = new Size(Wide, 10), Margin = new Padding(0, 14, 0, 0) };
            page.Controls.Add(step);
            page.Controls.Add(bar);
            Done();
        }

        void Say(string what, double part) => BeginInvoke(new Action(() => { step.Text = what; bar.Set(part); }));

        async Task Work()
        {
            Progress("Getting ready");
            working = true;
            try
            {
                await Task.Run(() => new Engine(drive, Say).Run(iso, room));
                working = false;
                Ready();
            }
            catch (Exception e) { working = false; Problem(e, "Windows has its room back. Nothing of yours was changed."); }
        }

        void Ready()
        {
            Fresh("Restart, and ProtOS starts", "At the next start, the PC opens ProtOS from its own disk. There you can try it first, or install it.");
            Row('1', "Click \"Install ProtOS\"", null);
            Row('2', "Choose \"Share disk with other operating system\"", "The room is prepared. Do not choose \"Use entire disk\": that deletes Windows.");
            Row('3', "Afterwards you choose at every start: ProtOS or Windows", "In ProtOS, the app \"From Windows\" shows your files and programs.");
            page.Controls.Add(Words("If you do not install it, the PC starts Windows again. This program can undo everything.", Quiet));
            foot.Controls.Add(Push("Restart now", () => { Process.Start("shutdown.exe", "/r /t 0"); }, true));
            foot.Controls.Add(Push("Later", Close));
            Done();
        }

        void Again()
        {
            Fresh("The installer is already on this PC", "Restart to use it, or take it away. Then Windows gets its room back.");
            foot.Controls.Add(Push("Restart now", async () => await Restart(), true));
            foot.Controls.Add(Push("Take it away", async () => await TakeAway()));
            Done();
        }

        async Task Restart()
        {
            try { await Task.Run(() => new Engine(drive, (a, b) => { }).StartAgain()); Process.Start("shutdown.exe", "/r /t 0"); }
            catch (Exception e) { Problem(e); }
        }

        async Task TakeAway()
        {
            Progress("Taking the installer away");
            working = true;
            try
            {
                await Task.Run(() => new Engine(drive, Say).Undo());
                working = false;
                await Look();
            }
            catch (Exception e) { working = false; Problem(e); }
        }

        void Problem(Exception e, string below = null)
        {
            Fresh("That did not work", below);
            Row('✕', e is SetupError ? e.Message : "Something unexpected happened.", e is SetupError ? null : e.Message);
            foot.Controls.Add(Push("Close", Close, true));
            foot.Controls.Add(Push("Try again", async () => { Start("Looking at this PC…"); await Look(); }));
            Done();
        }

        /// <summary>For pictures in tests: a page with made-up facts.</summary>
        void Example(string which)
        {
            facts = new Facts { Uefi = true, Gpt = true, Size = 475 * Engine.GB, Free = 290 * Engine.GB, Smallest = 190 * Engine.GB, Memory = 4 * Engine.GB, Locked = which == "trouble", OnBattery = which == "trouble", Bus = "SATA" };
            iso = which == "trouble" ? null : @"C:\Users\Anna\Downloads\protos-0.1-x86_64.iso";
            if (which == "trouble") { facts.Free = 30 * Engine.GB; facts.Uefi = false; }
            switch (which)
            {
                case "room": Room(); break;
                case "work": Progress("Getting ready"); step.Text = "Putting the installer on the disk"; bar.Set(0.4); break;
                case "ready": Ready(); break;
                case "problem": Problem(new SetupError("Windows says: The specified shrink size is too big.")); break;
                default: Check(); break;
            }
        }

        // ---------------------------------------------------------------- drawing

        class Bar : Control
        {
            double part;
            public Bar() { DoubleBuffered = true; }
            public void Set(double to) { part = Math.Max(0, Math.Min(1, to)); Invalidate(); }
            protected override void OnPaint(PaintEventArgs e)
            {
                using (var b = new SolidBrush(Card)) e.Graphics.FillRectangle(b, ClientRectangle);
                using (var b = new SolidBrush(Gold)) e.Graphics.FillRectangle(b, 0, 0, (int)(Width * part), Height);
            }
        }

        /// <summary>The disk as a bar: Windows on the left, ProtOS on the right.</summary>
        class Split : Control
        {
            double part;
            public Split() { DoubleBuffered = true; }
            public void Set(double to) { part = to; Invalidate(); }
            protected override void OnPaint(PaintEventArgs e)
            {
                e.Graphics.SmoothingMode = SmoothingMode.AntiAlias;
                var ours = (int)(Width * part);
                using (var b = new SolidBrush(Card)) e.Graphics.FillRectangle(b, 0, 0, Width - ours - 3, Height);
                using (var b = new SolidBrush(Gold)) e.Graphics.FillRectangle(b, Width - ours, 0, ours, Height);
                var flags = TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter;
                TextRenderer.DrawText(e.Graphics, "Windows", Font, new Rectangle(0, 0, Width - ours, Height), Bright, flags);
                TextRenderer.DrawText(e.Graphics, "ProtOS", Font, new Rectangle(Width - ours, 0, ours, Height), Back, flags);
            }
        }
    }
}
