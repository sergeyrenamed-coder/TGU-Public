// TGU Desktop Setup: a standalone RNMDTEAM interface over the embedded
// Inno Setup payload. No standard installation wizard is shown to users.
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.Reflection;
using System.Windows.Forms;

[assembly: AssemblyTitle("TGU Desktop Setup")]
[assembly: AssemblyCompany("RNMDTEAM")]
[assembly: AssemblyProduct("TGU Desktop")]
[assembly: AssemblyVersion("0.4.9.0")]
[assembly: AssemblyFileVersion("0.4.9.0")]

internal static class Installer
{
    internal static string InstallDirectory {
        get { return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "TGU Desktop"); }
    }

    internal static int Install(bool shortcut, string log, Action<string> stage)
    {
        // The payload is embedded, not downloaded or loaded from the working
        // directory. Extract only under the protected Program Files directory.
        string root = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
        string session = Path.Combine(root, "TGU-Setup-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(session);
        try {
            stage("Подготовка компонентов");
            string payload = Path.Combine(session, "TGU-Desktop-Payload-x64.exe");
            using (Stream src = Assembly.GetExecutingAssembly().GetManifestResourceStream("TguPayload")) {
                if (src == null) throw new InvalidDataException("Встроенный пакет не найден.");
                using (FileStream dst = new FileStream(payload, FileMode.CreateNew, FileAccess.Write, FileShare.None))
                    src.CopyTo(dst);
            }
            stage("Установка TGU Desktop и DPI");
            string args = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /TASKS=" +
                (shortcut ? "desktopicon" : "\"\"");
            if (!String.IsNullOrEmpty(log)) args += " /LOG=\"" + log + "\"";
            var start = new ProcessStartInfo(payload, args) {
                UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = session
            };
            using (Process process = Process.Start(start)) {
                if (process == null) throw new InvalidOperationException("Не удалось запустить установку.");
                process.WaitForExit();
                return process.ExitCode;
            }
        } finally {
            try { Directory.Delete(session, true); } catch (IOException) {} catch (UnauthorizedAccessException) {}
        }
    }

    [STAThread]
    private static int Main(string[] args)
    {
        bool silent = false;
        string log = null;
        foreach (string arg in args) {
            if (arg.Equals("/VERYSILENT", StringComparison.OrdinalIgnoreCase) ||
                arg.Equals("/SILENT", StringComparison.OrdinalIgnoreCase) ||
                arg.Equals("--silent", StringComparison.OrdinalIgnoreCase)) silent = true;
            if (arg.StartsWith("/LOG=", StringComparison.OrdinalIgnoreCase))
                log = arg.Substring(5).Trim('"');
        }
        if (silent) {
            try { return Install(true, log, delegate(string _) {}); }
            catch { return 1; }
        }
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        using (SetupWindow window = new SetupWindow()) Application.Run(window);
        return 0;
    }
}

internal sealed class SetupWindow : Form
{
    private static readonly Color Canvas = Color.FromArgb(12, 12, 12);
    private static readonly Color Surface = Color.FromArgb(24, 24, 24);
    private static readonly Color Line = Color.FromArgb(45, 45, 45);
    private static readonly Color Muted = Color.FromArgb(155, 155, 155);
    private readonly Label heading, description, status, secondary;
    private readonly Button action, close;
    private readonly CheckBox desktop;
    private readonly Panel progress;
    private readonly Timer timer;
    private readonly BackgroundWorker worker;
    private bool installing, complete;
    private int tick;
    private Point dragOrigin;
    private bool dragging;
    private Bitmap appIcon;

    internal SetupWindow()
    {
        Text = "TGU Desktop Setup";
        ClientSize = new Size(640, 430);
        StartPosition = FormStartPosition.CenterScreen;
        FormBorderStyle = FormBorderStyle.None;
        BackColor = Canvas;
        ForeColor = Color.White;
        Font = new Font("Segoe UI", 10F);
        AutoScaleMode = AutoScaleMode.Dpi;
        DoubleBuffered = true;
        SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint | ControlStyles.OptimizedDoubleBuffer, true);
        UpdateStyles();
        using (Stream stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("TguIcon")) {
            if (stream != null) using (Icon icon = new Icon(stream)) Icon = (Icon)icon.Clone();
        }
        using (Stream stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("TguAppIconPng")) {
            if (stream != null) using (Image image = Image.FromStream(stream)) appIcon = new Bitmap(image);
        }

        Panel titlebar = new Panel { Location = new Point(1,1), Size = new Size(638,48), BackColor = Surface };
        Controls.Add(titlebar);
        Label brand = MakeLabel("RNMDTEAM  /  INSTALLER", 20, 15, 450, 22, 10, true, Muted);
        titlebar.Controls.Add(brand);
        titlebar.MouseDown += BeginDrag;
        titlebar.MouseMove += MoveDrag;
        titlebar.MouseUp += EndDrag;
        brand.MouseDown += BeginDrag;
        brand.MouseMove += MoveDrag;
        brand.MouseUp += EndDrag;
        close = MakeButton("×", 589, 5, 40, 38, false);
        close.AccessibleName = "Закрыть";
        close.Click += delegate { if (!installing) Close(); };
        titlebar.Controls.Add(close);

        Panel logo = new Panel { Location = new Point(34, 76), Size = new Size(78,78), BackColor = Color.Black };
        logo.Paint += delegate(object sender, PaintEventArgs e) {
            using (Pen pen = new Pen(Line)) e.Graphics.DrawRectangle(pen, 0, 0, 77, 77);
            e.Graphics.InterpolationMode = InterpolationMode.HighQualityBicubic;
            e.Graphics.SmoothingMode = SmoothingMode.HighQuality;
            e.Graphics.PixelOffsetMode = PixelOffsetMode.HighQuality;
            if (appIcon != null) e.Graphics.DrawImage(appIcon, new Rectangle(9,9,60,60), 0, 0, appIcon.Width, appIcon.Height, GraphicsUnit.Pixel);
        };
        Controls.Add(logo);
        Controls.Add(MakeLabel("TGU DESKTOP   /   0.4.9", 132, 82, 465, 22, 10, true, Muted));
        Controls.Add(MakeLabel("Установка", 130, 105, 465, 43, 26, true, Color.White));

        Panel divider = new Panel { Location = new Point(34,173), Size = new Size(572,1), BackColor = Line };
        Controls.Add(divider);
        heading = MakeLabel("Всё готово", 34, 194, 570, 32, 18, true, Color.White);
        description = MakeLabel("TGU Desktop и DPI будут установлены автоматически.", 34, 230, 572, 46, 11, false, Muted);
        Controls.Add(heading);
        Controls.Add(description);
        desktop = new CheckBox { Text = "Создать ярлык на рабочем столе", Location = new Point(34,286),
            Size = new Size(400,28), ForeColor = Color.White, BackColor = Canvas, Checked = true, FlatStyle = FlatStyle.Flat };
        Controls.Add(desktop);
        status = MakeLabel("", 34, 286, 572, 26, 10, false, Color.White);
        status.Visible = false;
        Controls.Add(status);
        progress = new Panel { Location = new Point(34,320), Size = new Size(572,5), BackColor = Line, Visible = false };
        progress.Paint += PaintProgress;
        Controls.Add(progress);
        secondary = MakeLabel("WINDOWS x64  ·  OFFLINE", 34, 370, 340, 23, 9, true, Muted);
        Controls.Add(secondary);
        action = MakeButton("Установить", 410, 357, 196, 44, true);
        action.Click += ActionClick;
        Controls.Add(action);
        AcceptButton = action;
        CancelButton = close;
        FormClosing += delegate(object sender, FormClosingEventArgs e) { if (installing) e.Cancel = true; };

        timer = new Timer { Interval = 30 };
        timer.Tick += delegate { tick = (tick + 5) % (progress.Width + 120); progress.Invalidate(); };
        worker = new BackgroundWorker { WorkerReportsProgress = true };
        worker.DoWork += delegate(object sender, DoWorkEventArgs e) {
            e.Result = Installer.Install((bool)e.Argument, null, delegate(string stage) { worker.ReportProgress(0, stage); });
        };
        worker.ProgressChanged += delegate(object sender, ProgressChangedEventArgs e) { status.Text = (string)e.UserState; };
        worker.RunWorkerCompleted += Finished;
    }

    private static Label MakeLabel(string text, int x, int y, int width, int height, float size, bool bold, Color color)
    {
        return new Label { Text = text, Location = new Point(x,y), Size = new Size(width,height),
            ForeColor = color, BackColor = Color.Transparent, Font = new Font("Segoe UI",size,bold ? FontStyle.Bold : FontStyle.Regular) };
    }

    private static Button MakeButton(string text, int x, int y, int width, int height, bool primary)
    {
        var b = new Button { Text = text, Location = new Point(x,y), Size = new Size(width,height),
            FlatStyle = FlatStyle.Flat, Cursor = Cursors.Hand, UseVisualStyleBackColor = false,
            BackColor = primary ? Color.White : Surface, ForeColor = primary ? Color.Black : Color.White,
            Font = new Font("Segoe UI", 11F, FontStyle.Bold) };
        b.FlatAppearance.BorderSize = 0;
        b.FlatAppearance.MouseOverBackColor = primary ? Color.FromArgb(215,215,215) : Color.FromArgb(52,52,52);
        b.FlatAppearance.MouseDownBackColor = primary ? Color.FromArgb(190,190,190) : Line;
        return b;
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        base.OnPaint(e);
        using (Pen pen = new Pen(Line)) e.Graphics.DrawRectangle(pen, 0,0,ClientSize.Width-1,ClientSize.Height-1);
    }
    private void PaintProgress(object sender, PaintEventArgs e)
    {
        int x = tick - 120;
        using (Brush white = new SolidBrush(Color.White)) e.Graphics.FillRectangle(white, x, 0, 120, progress.Height);
    }
    private void BeginDrag(object sender, MouseEventArgs e) {
        if (e.Button == MouseButtons.Left) { dragging = true; dragOrigin = new Point(Cursor.Position.X - Left, Cursor.Position.Y - Top); }
    }
    private void MoveDrag(object sender, MouseEventArgs e) {
        if (dragging && e.Button == MouseButtons.Left) Location = new Point(Cursor.Position.X - dragOrigin.X, Cursor.Position.Y - dragOrigin.Y);
    }
    private void EndDrag(object sender, MouseEventArgs e) { dragging = false; }

    private void ActionClick(object sender, EventArgs e)
    {
        if (installing) return;
        if (complete) {
            try {
                string app = Path.Combine(Installer.InstallDirectory, "tgu-desktop.exe");
                Process.Start(new ProcessStartInfo(app) { WorkingDirectory = Installer.InstallDirectory, UseShellExecute = true });
                Close();
            } catch (Exception ex) { description.Text = "Не удалось открыть приложение: " + ex.Message; }
            return;
        }
        installing = true;
        action.Enabled = false;
        close.Enabled = false;
        heading.Text = "Установка";
        description.Text = "Не закрывайте окно до завершения.";
        desktop.Visible = false;
        status.Text = "Подготовка";
        status.Visible = true;
        progress.Visible = true;
        action.Text = "Установка…";
        timer.Start();
        worker.RunWorkerAsync(desktop.Checked);
    }

    private void Finished(object sender, RunWorkerCompletedEventArgs e)
    {
        timer.Stop();
        progress.Visible = false;
        status.Visible = false;
        installing = false;
        close.Enabled = true;
        action.Enabled = true;
        if (e.Error == null && (int)e.Result == 0) {
            complete = true;
            heading.Text = "Готово";
            description.Text = "TGU Desktop и DPI успешно установлены.";
            secondary.Text = "УСТАНОВКА ЗАВЕРШЕНА";
            action.Text = "Открыть TGU";
        } else {
            heading.Text = "Не удалось установить";
            description.Text = e.Error != null ? e.Error.Message : "Код ошибки: " + (int)e.Result + ". Проверьте предыдущую установку TGU.";
            secondary.Text = "ПОВТОРНАЯ ПОПЫТКА";
            desktop.Visible = true;
            action.Text = "Повторить";
        }
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) { if (appIcon != null) appIcon.Dispose(); timer.Dispose(); worker.Dispose(); }
        base.Dispose(disposing);
    }
}
