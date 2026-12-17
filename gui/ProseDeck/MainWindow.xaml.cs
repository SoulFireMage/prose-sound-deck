using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Text;
using System.Text.Json.Nodes;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Media;
using Microsoft.Win32;

namespace ProseDeck;

public partial class MainWindow : Window
{
    private DeckClient? _deck;
    private readonly Settings _settings = Settings.Load();

    // The chapter on screen, and its analysis.
    private string _text = "";
    private string? _path;
    private List<SignalInfo> _signals = [];
    private bool _dirty;

    // A transform or mix result waiting to be kept or discarded.
    private string? _resultText;
    private List<SignalInfo>? _resultSignals;
    private HashSet<int> _changedParas = [];
    private Dictionary<int, string> _originalParas = [];

    // Bumped whenever the document on screen changes, so a late reply for an older one is dropped.
    private int _docGen;
    private bool _busy;

    private SignalInfo? _selected;
    private string _stream = "all";
    private int? _cursor; // char index of the last clicked passage

    private readonly ObservableCollection<SignalRow> _rows = [];
    private readonly Dictionary<string, double> _targets = []; // "signal@stream" → delta
    private readonly List<RuleItem> _rules = [];

    // Text runs on screen, for jumping and selecting by character index.
    private readonly List<(int Start, int End, Run Run)> _runs = [];

    public MainWindow()
    {
        InitializeComponent();
        var view = CollectionViewSource.GetDefaultView(_rows);
        view.GroupDescriptions.Add(new PropertyGroupDescription(nameof(SignalRow.Family)));
        SignalList.ItemsSource = view;
        Doc.IsInactiveSelectionHighlightEnabled = true;
        // Selection in amber, so it never reads as part of the blue/orange heat-map.
        Doc.SelectionBrush = new SolidColorBrush(Color.FromRgb(0xE8, 0xB3, 0x2E));
        Doc.SelectionOpacity = 0.45;
        // For automated checks: open without taking focus from whatever the user is doing.
        if (Environment.GetEnvironmentVariable("PROSEDECK_NOACTIVATE") == "1") ShowActivated = false;
        StylePlotEmpty();
        ApplySettings();
    }

    // ------------------------------------------------------------------------------------------
    // Start-up and shut-down
    // ------------------------------------------------------------------------------------------

    private async void Window_Loaded(object sender, RoutedEventArgs e)
    {
        string path;
        try { path = DeckClient.FindEngine(); }
        catch (Exception ex) { SetStatus(ex.Message); return; }
        try
        {
            _deck = DeckClient.Start(path, _settings.PosModel);
            var ping = await _deck.Request("ping");
            SetStatus($"Engine {ping?["engine"]} ready ({path}).");
            await LoadRules();
            await LoadKeyStatus();
        }
        catch (Exception ex)
        {
            SetStatus("Could not start the engine: " + ex.Message);
            _deck?.Dispose();
            _deck = null;
            return;
        }
        var args = Environment.GetCommandLineArgs();
        if (args.Length > 1 && File.Exists(args[1])) await OpenFile(args[1]);
    }

    private void Window_Closing(object? sender, CancelEventArgs e)
    {
        if (_busy &&
            MessageBox.Show(this, "A run is still in progress; its result will be lost. Close anyway?", "Prose Sound Deck",
                MessageBoxButton.YesNo, MessageBoxImage.Warning) != MessageBoxResult.Yes)
        {
            e.Cancel = true;
            return;
        }
        // Ask about each unsaved version by name, the result first.
        if (_resultText != null && !_busy)
        {
            var r = MessageBox.Show(this, "A result is waiting to be kept or discarded.\n\nSave the RESULT to a file before closing?",
                "Prose Sound Deck", MessageBoxButton.YesNoCancel, MessageBoxImage.Warning);
            if (r == MessageBoxResult.Cancel || (r == MessageBoxResult.Yes && !SaveVersion(result: true))) { e.Cancel = true; return; }
        }
        if (_dirty && !_busy)
        {
            var r = MessageBox.Show(this, "The text has changes that are not saved.\n\nSave the TEXT to a file before closing?",
                "Prose Sound Deck", MessageBoxButton.YesNoCancel, MessageBoxImage.Warning);
            if (r == MessageBoxResult.Cancel || (r == MessageBoxResult.Yes && !SaveVersion(result: false))) e.Cancel = true;
        }
    }

    private void Window_Closed(object? sender, EventArgs e)
    {
        SaveSettings();
        _deck?.Dispose();
    }

    private async Task LoadRules()
    {
        var rules = await _deck!.Request("rules");
        _rules.Clear();
        foreach (var r in rules!.AsArray())
        {
            var id = r!["id"]!.GetValue<string>();
            var safety = r["safety"]!.GetValue<string>();
            if (!r["available"]!.GetValue<bool>() || safety == "user" || id == "typo.quote_style") continue;
            _rules.Add(new RuleItem
            {
                Id = id,
                Safe = safety == "safe",
                Description = r["description"]!.GetValue<string>(),
                On = _settings.Rules.TryGetValue(id, out var on) ? on : safety == "safe",
            });
        }
        RuleList.ItemsSource = null;
        RuleList.ItemsSource = _rules;
    }

    private async Task LoadKeyStatus()
    {
        var keys = await _deck!.Request("keys");
        var set = keys!.AsObject().Where(kv => kv.Value != null).Select(kv => kv.Key).ToList();
        KeyStatus.Text = set.Count == 0
            ? "No API keys set. Run 'deck keys init' and paste a key into ~/.prosedeck/keys.toml."
            : "Keys set for: " + string.Join(", ", set) + ".";
    }

    // ------------------------------------------------------------------------------------------
    // Opening, analysing, saving
    // ------------------------------------------------------------------------------------------

    private async void Open_Executed(object sender, ExecutedRoutedEventArgs e)
    {
        if (_busy) { SetStatus("Wait for the current run to finish before opening another chapter."); return; }
        var dlg = new OpenFileDialog { Filter = "Text and Markdown|*.md;*.txt;*.markdown|All files|*.*" };
        if (_settings.LastFolder is { } f && Directory.Exists(f)) dlg.InitialDirectory = f;
        if (dlg.ShowDialog(this) == true) await OpenFile(dlg.FileName);
    }

    private async void Window_Drop(object sender, DragEventArgs e)
    {
        if (_busy) { SetStatus("Wait for the current run to finish before opening another chapter."); return; }
        if (e.Data.GetData(DataFormats.FileDrop) is string[] { Length: > 0 } files) await OpenFile(files[0]);
    }

    private async Task OpenFile(string path)
    {
        if (_busy) return;
        if ((_dirty || _resultText != null) && !ConfirmDiscard()) return;
        string text;
        try
        {
            text = File.ReadAllText(path).Replace("\r\n", "\n");
        }
        catch (Exception ex)
        {
            SetStatus("Could not open the file: " + ex.Message);
            return;
        }
        _docGen++;
        _text = text;
        _path = path;
        _settings.LastFolder = Path.GetDirectoryName(path);
        _dirty = false;
        ClearResult();
        ClearReport();
        _signals = [];
        _rows.Clear();
        _cursor = null;
        UpdateSignalPanel();
        DocTitle.Text = Path.GetFileName(path);
        Render(); // show the new text at once, whether or not analysis succeeds
        if (string.IsNullOrWhiteSpace(_text)) { SetStatus("That file is empty."); return; }
        await Analyse();
    }

    private bool ConfirmDiscard() =>
        MessageBox.Show(this, "The text on screen has changes that are not saved (or a result is waiting). Open another file anyway?", "Prose Sound Deck",
            MessageBoxButton.YesNo, MessageBoxImage.Question) == MessageBoxResult.Yes;

    private async Task Analyse()
    {
        if (_deck == null || _text.Length == 0) return;
        var gen = _docGen;
        await Run("Analysing…", async () =>
        {
            var (signals, parser) = await AnalyseReport(_text);
            if (gen != _docGen) return;
            _signals = signals;
            var words = _text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries).Length;
            SetStatus($"{words:N0} words · {_signals.Count} signals measured · parser: {parser}.");
            RebuildRows();
            Render();
        });
    }

    private async Task<List<SignalInfo>> AnalyseText(string text) => (await AnalyseReport(text)).Signals;

    /// <summary>The signals, and the parser label naming the POS model and what it was trained on.</summary>
    private async Task<(List<SignalInfo> Signals, string Parser)> AnalyseReport(string text)
    {
        var report = await _deck!.Request("analyze", new JsonObject { ["text"] = text });
        var parser = report?["version"]?["parser"]?.GetValue<string>() ?? "unknown";
        return (Analysis.Parse(report!, new OffsetMap(text)), parser);
    }

    private void SaveAs_Executed(object sender, ExecutedRoutedEventArgs e)
    {
        if (_busy) { SetStatus("Wait for the current run to finish before saving."); return; }
        SaveVersion(result: ShowingResult);
    }

    /// <summary>Write to a temporary file beside the target, then move it over the target, so a
    /// failed write never leaves a half-written chapter.</summary>
    private static void WriteAtomically(string path, string text)
    {
        var dir = Path.GetDirectoryName(Path.GetFullPath(path))!;
        var tmp = Path.Combine(dir, $".{Path.GetFileName(path)}.{Guid.NewGuid():N}.tmp");
        try
        {
            using (var fs = new FileStream(tmp, FileMode.CreateNew, FileAccess.Write))
            using (var w = new StreamWriter(fs, new UTF8Encoding(false)))
                w.Write(text);
            File.Move(tmp, path, overwrite: true);
        }
        finally
        {
            try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
        }
    }

    /// <summary>Save the result (`result`) or the text. Save As passes the version on screen.
    /// Returns false if nothing was saved.</summary>
    private bool SaveVersion(bool result)
    {
        if (result && _resultText == null) return false;
        var text = result ? _resultText! : _text;
        if (text.Length == 0) return false;
        var dlg = new SaveFileDialog
        {
            Title = result ? "Save the result" : "Save the text",
            Filter = "Markdown|*.md|Text|*.txt|All files|*.*",
            FileName = _path == null ? "chapter.md" : Path.GetFileNameWithoutExtension(_path) + (result ? "-mixed" : "") + Path.GetExtension(_path),
        };
        if (_path != null) dlg.InitialDirectory = Path.GetDirectoryName(_path);
        if (dlg.ShowDialog(this) != true) return false;
        try
        {
            WriteAtomically(dlg.FileName, text.Replace("\r\n", "\n").Replace("\r", "\n").Replace("\n", Environment.NewLine));
        }
        catch (Exception ex)
        {
            SetStatus("Could not save: " + ex.Message);
            return false;
        }
        // Saving the result adopts it: it becomes the document, at its new path.
        if (result) AdoptResult();
        _dirty = false;
        _path = dlg.FileName;
        DocTitle.Text = Path.GetFileName(dlg.FileName);
        SetStatus((result ? "Saved the result to " : "Saved ") + dlg.FileName);
        return true;
    }

    // ------------------------------------------------------------------------------------------
    // Signals list and stream
    // ------------------------------------------------------------------------------------------

    private void RebuildRows()
    {
        var keep = _selected?.Id ?? _settings.LastSignal ?? "echo.near";
        _rows.Clear();
        foreach (var s in _signals) _rows.Add(new SignalRow(s));
        UpdateBadges();
        var row = _rows.FirstOrDefault(r => r.Info.Id == keep) ?? _rows.FirstOrDefault();
        SignalList.SelectedItem = row;
    }

    private void UpdateBadges()
    {
        foreach (var r in _rows)
        {
            var mine = _targets.Where(t => t.Key.StartsWith(r.Info.Id + "@", StringComparison.Ordinal)).Select(t => t.Value).ToList();
            r.Badge = mine.Count == 0 ? "" : string.Join(" ", mine.Select(Fmt));
        }
        var list = _targets.Select(t => new { t.Key, Text = $"{Pretty(t.Key)}   {Fmt(t.Value)} σ" }).ToList();
        TargetList.ItemsSource = list;
        NoTargets.Visibility = list.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
    }

    private static string Fmt(double d) => (d > 0 ? "+" : d < 0 ? "−" : "") + Math.Abs(d).ToString("0.##", CultureInfo.InvariantCulture);

    private string Pretty(string key)
    {
        var (sig, stream) = (key.Split('@')[0], key.Split('@')[1]);
        var label = _signals.FirstOrDefault(s => s.Id == sig)?.Label ?? sig;
        return stream == "all" ? label : $"{label} ({stream})";
    }

    private void SignalList_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        _selected = (SignalList.SelectedItem as SignalRow)?.Info;
        if (_selected != null) _settings.LastSignal = _selected.Id;
        UpdateSignalPanel();
        Render();
    }

    private void StreamBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        _stream = (StreamBox.SelectedItem as ComboBoxItem)?.Tag as string ?? "all";
        if (!IsLoaded) return;
        UpdateSignalPanel();
        Render();
    }

    private SignalStream? CurrentStream(List<SignalInfo>? signals = null)
    {
        if (_selected == null) return null;
        var sig = (signals ?? _signals).FirstOrDefault(s => s.Id == _selected.Id);
        if (sig == null) return null;
        return sig.Streams.TryGetValue(_stream, out var st) ? st : sig.Streams.GetValueOrDefault("all");
    }

    private bool _settingSlider;

    private void UpdateSignalPanel()
    {
        if (_selected == null)
        {
            SignalName.Text = SignalDesc.Text = SignalStats.Text = "";
            TargetLabel.Text = "Select a signal";
            TargetSlider.IsEnabled = false;
            return;
        }
        SignalName.Text = _selected.Label;
        SignalDesc.Text = _selected.Description;
        var st = CurrentStream();
        var streamNote = st != null && st.Name != _stream ? $" (only measured on all text)" : "";
        SignalStats.Text = st?.Median is { } m
            ? $"Median {m:0.###} · usual range {st.P10:0.###}–{st.P90:0.###} · {st.Samples.Count} samples{streamNote}"
            : "Not enough text in this stream to measure." + streamNote;
        var key = TargetKey();
        TargetLabel.Text = Pretty(key);
        _settingSlider = true;
        TargetSlider.Value = _targets.GetValueOrDefault(key);
        _settingSlider = false;
        TargetSlider.IsEnabled = true;
        TargetValue.Text = TargetSlider.Value == 0 ? "off" : Fmt(TargetSlider.Value) + " σ";
    }

    private string TargetKey()
    {
        var st = CurrentStream();
        return $"{_selected!.Id}@{st?.Name ?? "all"}";
    }

    private void TargetSlider_ValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (_settingSlider || _selected == null) return;
        var key = TargetKey();
        if (Math.Abs(e.NewValue) < 1e-9) _targets.Remove(key); else _targets[key] = e.NewValue;
        TargetValue.Text = e.NewValue == 0 ? "off" : Fmt(e.NewValue) + " σ";
        UpdateBadges();
    }

    private void RemoveTarget_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is string key) _targets.Remove(key);
        UpdateBadges();
        UpdateSignalPanel();
    }

    // ------------------------------------------------------------------------------------------
    // Rendering: waveform and heat-mapped manuscript
    // ------------------------------------------------------------------------------------------

    private void Render()
    {
        RenderPlot();
        RenderDoc();
    }

    private void StylePlotEmpty()
    {
        var plt = Plot.Plot;
        plt.Clear();
        plt.FigureBackground.Color = ScottPlot.Color.FromHex("#FFFFFF");
        plt.DataBackground.Color = ScottPlot.Color.FromHex("#FFFFFF");
        plt.Axes.Color(ScottPlot.Color.FromHex("#8A857C"));
        plt.Grid.MajorLineColor = ScottPlot.Color.FromHex("#EFECE6");
        plt.Axes.Bottom.Label.Text = "Position in chapter (%)";
        plt.Axes.Bottom.Label.FontSize = 12;
        plt.Axes.Left.Label.FontSize = 12;
        plt.Axes.Bottom.TickLabelStyle.FontSize = 11;
        plt.Axes.Left.TickLabelStyle.FontSize = 11;
        plt.Axes.SetLimitsX(0, 100);
        Plot.Refresh();
    }

    private void RenderPlot()
    {
        StylePlotEmpty();
        var plt = Plot.Plot;
        var shown = _resultText ?? _text;
        var st = CurrentStream();
        PlotHint.Visibility = st == null ? Visibility.Visible : Visibility.Collapsed;
        if (st == null || _text.Length == 0) { Plot.Refresh(); return; }

        if (st.P10 is { } lo && st.P90 is { } hi && hi > lo)
        {
            var band = plt.Add.VerticalSpan(lo, hi);
            band.FillStyle.Color = ScottPlot.Color.FromHex("#1F7A72").WithAlpha(0.07);
            band.LineStyle.Width = 0;
        }
        if (st.Median is { } med)
        {
            var ml = plt.Add.HorizontalLine(med);
            ml.LineStyle.Color = ScottPlot.Color.FromHex("#1F7A72").WithAlpha(0.45);
            ml.LineStyle.Pattern = ScottPlot.LinePattern.Dashed;
            ml.LineStyle.Width = 1;
        }

        // With a result on screen: the original in grey, the result in colour.
        var resultSt = _resultSignals != null ? CurrentStream(_resultSignals) : null;
        AddSeries(st, _text.Length, resultSt != null ? "#B7B2A9" : "#1F7A72", resultSt != null ? "before" : null);
        if (resultSt != null) AddSeries(resultSt, _resultText!.Length, "#D9764F", "after");
        if (resultSt != null)
        {
            plt.ShowLegend(ScottPlot.Alignment.UpperLeft);
            plt.Legend.FontSize = 11;
        }

        if (_cursor is { } c && shown.Length > 0)
        {
            var vl = plt.Add.VerticalLine(100.0 * c / shown.Length);
            vl.LineStyle.Color = ScottPlot.Color.FromHex("#2B2A28").WithAlpha(0.5);
            vl.LineStyle.Width = 1;
        }
        plt.Axes.Left.Label.Text = _selected!.Unit;
        plt.Axes.AutoScaleY();
        plt.Axes.SetLimitsX(0, 100);
        Plot.Refresh();
    }

    private void AddSeries(SignalStream st, int length, string hex, string? legend)
    {
        var plt = Plot.Plot;
        var colour = ScottPlot.Color.FromHex(hex);
        var pts = st.Samples.Where(s => s.Value.HasValue).ToList();
        if (pts.Count == 0) return;
        var xs = pts.Select(s => 100.0 * (s.Start + s.End) / 2 / Math.Max(1, length)).ToArray();
        var dots = plt.Add.ScatterPoints(xs, pts.Select(s => s.Value!.Value).ToArray());
        dots.Color = colour.WithAlpha(0.35);
        dots.MarkerSize = pts.Count > 150 ? 3 : 5;
        // The smoothed line is drawn per scene: it does not run across a scene break.
        var first = true;
        foreach (var scene in st.Samples.Where(s => s.Smoothed.HasValue).GroupBy(s => s.Scene))
        {
            var sm = scene.ToList();
            var xs2 = sm.Select(s => 100.0 * (s.Start + s.End) / 2 / Math.Max(1, length)).ToArray();
            var ys2 = sm.Select(s => s.Smoothed!.Value).ToArray();
            if (sm.Count == 1) { xs2 = [xs2[0], xs2[0]]; ys2 = [ys2[0], ys2[0]]; }
            var line = plt.Add.ScatterLine(xs2, ys2);
            line.Color = colour;
            line.LineWidth = 2.2f;
            if (legend != null && first) line.LegendText = legend;
            first = false;
        }
    }

    private void RenderDoc()
    {
        var text = ShowingResult ? _resultText! : _text;
        var st = ShowingResult && _resultSignals != null ? CurrentStream(_resultSignals) : CurrentStream();
        var heat = Heat(text.Length, st);
        var doc = new FlowDocument { PagePadding = new Thickness(0), LineHeight = 26, TextAlignment = TextAlignment.Left };
        _runs.Clear();
        int pi = 0;
        foreach (var (ps, pe) in Paragraphs(text))
        {
            var para = new Paragraph { Margin = new Thickness(0, 0, 0, 14) };
            var line = text[ps..pe];
            if (line.StartsWith('#')) { para.FontWeight = FontWeights.SemiBold; para.FontFamily = new FontFamily("Segoe UI Variable Display, Segoe UI"); para.FontSize = 20; }
            if (ShowingResult && _changedParas.Contains(pi))
            {
                para.BorderBrush = new SolidColorBrush(Color.FromRgb(0x5B, 0xA8, 0x67));
                para.BorderThickness = new Thickness(3, 0, 0, 0);
                para.Padding = new Thickness(10, 0, 0, 0);
                if (_originalParas.TryGetValue(pi, out var orig))
                    para.ToolTip = new ToolTip { Content = new TextBlock { Text = "Before:\n" + orig, TextWrapping = TextWrapping.Wrap, MaxWidth = 520 } };
            }
            // Runs of equal colour, split at line breaks.
            int i = ps;
            while (i < pe)
            {
                if (text[i] == '\n') { para.Inlines.Add(new LineBreak()); i++; continue; }
                int j = i + 1;
                while (j < pe && text[j] != '\n' && heat[j] == heat[i]) j++;
                var run = new Run(text[i..j]);
                if (heat[i] != 0) run.Background = HeatBrush(heat[i]);
                para.Inlines.Add(run);
                _runs.Add((i, j, run));
                i = j;
            }
            doc.Blocks.Add(para);
            pi++;
        }
        var offset = Doc.VerticalOffset;
        Doc.Document = doc;
        Doc.ScrollToVerticalOffset(offset);
    }

    private bool ShowingResult => _resultText != null && ShowOriginal.IsChecked != true;

    /// <summary>Paragraphs as [start, end) character ranges: runs of non-blank lines.</summary>
    private static List<(int, int)> Paragraphs(string text)
    {
        var list = new List<(int, int)>();
        int i = 0;
        while (i < text.Length)
        {
            // Skip blank lines.
            while (i < text.Length)
            {
                int eol = text.IndexOf('\n', i);
                if (eol < 0) eol = text.Length;
                if (!string.IsNullOrWhiteSpace(text[i..eol])) break;
                i = eol + 1;
            }
            if (i >= text.Length) break;
            int start = i;
            int end = i;
            while (i < text.Length)
            {
                int eol = text.IndexOf('\n', i);
                if (eol < 0) eol = text.Length;
                if (string.IsNullOrWhiteSpace(text[i..eol])) break;
                end = eol;
                i = eol + 1;
            }
            list.Add((start, end));
        }
        return list;
    }

    /// <summary>Per-character heat bucket (−6..6, in half-deviations), averaged over windows.</summary>
    private static sbyte[] Heat(int length, SignalStream? st)
    {
        var heat = new sbyte[length + 1];
        if (st?.Median is not { } med || st.Samples.Count == 0) return heat;
        var spread = (st.P90 - st.P10) / 2.563 ?? 0;
        if (spread <= 1e-12) spread = Math.Max(Math.Abs(med) * 0.1, 1e-6);
        var sum = new double[length + 2];
        var cnt = new int[length + 2];
        foreach (var s in st.Samples)
        {
            if (s.Value is not { } v) continue;
            int a = Math.Clamp(s.Start, 0, length), b = Math.Clamp(s.End, 0, length);
            if (b <= a) continue;
            var z = (v - med) / spread;
            sum[a] += z; sum[b] -= z;
            cnt[a]++; cnt[b]--;
        }
        double acc = 0; int n = 0;
        for (int i = 0; i < length; i++)
        {
            acc += sum[i]; n += cnt[i];
            if (n > 0) heat[i] = (sbyte)Math.Clamp(Math.Round(acc / n * 2), -6, 6);
        }
        return heat;
    }

    private static readonly Dictionary<sbyte, SolidColorBrush> _heatBrushes = [];

    private static SolidColorBrush HeatBrush(sbyte h)
    {
        if (_heatBrushes.TryGetValue(h, out var b)) return b;
        var strength = Math.Min(Math.Abs(h) / 6.0, 1.0);
        // Small deviations stay clear: start at one deviation.
        var alpha = (byte)(Math.Max(0, strength - 0.15) / 0.85 * 115);
        var c = h > 0 ? Color.FromArgb(alpha, 0xD9, 0x76, 0x4F) : Color.FromArgb(alpha, 0x3F, 0x7F, 0xB8);
        b = new SolidColorBrush(c);
        b.Freeze();
        _heatBrushes[h] = b;
        return b;
    }

    // ------------------------------------------------------------------------------------------
    // Navigation: click the waveform or an island to jump to the text
    // ------------------------------------------------------------------------------------------

    private void Plot_MouseLeftButtonUp(object sender, MouseButtonEventArgs e)
    {
        var st = ShowingResult && _resultSignals != null ? CurrentStream(_resultSignals) : CurrentStream();
        if (st == null || st.Samples.Count == 0) return;
        var p = e.GetPosition(Plot);
        var scale = Plot.DisplayScale;
        var coords = Plot.Plot.GetCoordinates(new ScottPlot.Pixel((float)(p.X * scale), (float)(p.Y * scale)));
        var length = (ShowingResult ? _resultText! : _text).Length;
        var target = coords.X / 100.0 * length;
        var best = st.Samples.MinBy(s => Math.Abs((s.Start + s.End) / 2.0 - target));
        if (best == null) return;
        _cursor = (best.Start + best.End) / 2;
        RenderPlot();
        SelectRange(best.Start, best.End);
        SetStatus(best.Value is { } v ? $"{_selected!.Label}: {v:0.###} here (chapter median {st.Median:0.###})." : "No value here.");
    }

    private void PrevOutlier_Click(object sender, RoutedEventArgs e) => JumpOutlier(-1);

    private void NextOutlier_Click(object sender, RoutedEventArgs e) => JumpOutlier(+1);

    /// <summary>Jump to the next (or previous) passage whose smoothed value leaves the usual range.</summary>
    private void JumpOutlier(int dir)
    {
        var st = ShowingResult && _resultSignals != null ? CurrentStream(_resultSignals) : CurrentStream();
        if (st?.P10 is not { } lo || st.P90 is not { } hi) return;
        // Runs of samples outside [p10, p90]; each run is one outlier passage.
        var runs = new List<(Sample First, Sample Last, double Peak)>();
        Sample? first = null, last = null;
        double peak = 0;
        foreach (var s in st.Samples)
        {
            var v = s.Smoothed ?? s.Value;
            var outside = v is { } x && (x < lo || x > hi);
            if (first != null && s.Scene != first.Scene)
            {
                runs.Add((first, last!, peak)); // a run never spans a scene break
                first = null;
                peak = 0;
            }
            if (outside)
            {
                first ??= s;
                last = s;
                peak = Math.Max(peak, Math.Abs(v!.Value - (st.Median ?? 0)));
            }
            else if (first != null)
            {
                runs.Add((first, last!, peak));
                first = null;
                peak = 0;
            }
        }
        if (first != null) runs.Add((first, last!, peak));
        if (runs.Count == 0) { SetStatus($"No passage of {_selected!.Label.ToLowerInvariant()} sits outside this chapter's usual range."); return; }
        var here = _cursor ?? (dir > 0 ? -1 : int.MaxValue);
        var pick = dir > 0
            ? runs.FirstOrDefault(r => r.First.Start > here)
            : runs.LastOrDefault(r => r.First.Start < here);
        if (pick.First == null) pick = dir > 0 ? runs[0] : runs[^1]; // wrap round
        _cursor = pick.First.Start;
        RenderPlot();
        SelectRange(pick.First.Start, pick.Last.End);
        var idx = runs.IndexOf(pick) + 1;
        var side = (pick.First.Smoothed ?? pick.First.Value) > hi ? "high" : "low";
        SetStatus($"Outlier {idx} of {runs.Count}: {_selected!.Label.ToLowerInvariant()} runs {side} here.");
    }

    private void IslandList_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (IslandList.SelectedItem is not IslandItem it) return;
        if (it.Start < 0 || _resultText == null) { SetStatus(it.Hint); return; }
        if (ShowOriginal.IsChecked == true) ShowOriginal.IsChecked = false;
        SelectRange(it.Start, Math.Min(Math.Max(it.End, it.Start + 1), _resultText.Length));
        SetStatus(it.Title);
    }

    private void SelectRange(int start, int end)
    {
        if (_runs.Count == 0) return;
        var text = ShowingResult ? _resultText! : _text;
        // Never split a surrogate pair.
        if (start > 0 && start < text.Length && char.IsLowSurrogate(text[start])) start--;
        end = Math.Max(end, start + 1);
        if (end > 0 && end < text.Length && char.IsLowSurrogate(text[end])) end++;
        // Start: the run containing it, else the next one. End: the run containing it, else the
        // previous one (so a range ending on a blank line stops in its own paragraph).
        var first = _runs.FirstOrDefault(r => start < r.End);
        if (first.Run == null) first = _runs[^1];
        var last = _runs.LastOrDefault(r => r.Start < end);
        if (last.Run == null || last.Start < first.Start) last = first;
        var a = first.Run.ContentStart.GetPositionAtOffset(Math.Clamp(start - first.Start, 0, first.End - first.Start));
        var b = last.Run.ContentStart.GetPositionAtOffset(Math.Clamp(end - last.Start, 0, last.End - last.Start));
        if (a == null || b == null) return;
        Doc.Selection.Select(a, b);
        // A freshly built document has no layout yet: lay it out before measuring.
        Doc.UpdateLayout();
        var rect = a.GetCharacterRect(LogicalDirection.Forward);
        if (rect.IsEmpty || double.IsInfinity(rect.Top)) { first.Run.BringIntoView(); return; }
        Doc.ScrollToVerticalOffset(Math.Max(0, Doc.VerticalOffset + rect.Top - 90));
    }

    // ------------------------------------------------------------------------------------------
    // Transform and mix
    // ------------------------------------------------------------------------------------------

    private JsonObject TransformConfig()
    {
        var enable = new JsonArray();
        var disable = new JsonArray();
        foreach (var r in _rules)
        {
            if (r.Safe && !r.On) disable.Add(r.Id);
            if (!r.Safe && r.On) enable.Add(r.Id);
        }
        return new JsonObject { ["enable"] = enable, ["disable"] = disable };
    }

    private JsonObject? Preset(out string? problem)
    {
        problem = null;
        var targets = new JsonArray();
        foreach (var (key, delta) in _targets)
        {
            var parts = key.Split('@');
            targets.Add(new JsonObject { ["signal"] = parts[0], ["stream"] = parts[1], ["delta"] = delta });
        }
        if (targets.Count == 0) { problem = "Set at least one target first: pick a signal and move the slider."; return null; }
        if (ModelBox.Text.Trim().Length == 0) { problem = "Enter a model name first."; return null; }
        if (ProviderName != "anthropic" && MaxCostBox.Text.Trim().Length > 0 && (!TryNum(PriceInBox.Text, out _) || !TryNum(PriceOutBox.Text, out _)))
        { problem = "A cost cap needs both prices for this provider ($ per million tokens in and out), or clear Max cost."; return null; }
        var provider = new JsonObject
        {
            ["name"] = ProviderName,
            ["model"] = ModelBox.Text.Trim(),
            ["effort"] = (EffortBox.SelectedItem as ComboBoxItem)?.Content as string ?? "low",
        };
        if (ProviderName != "anthropic")
        {
            if (TryNum(PriceInBox.Text, out var pin)) provider["price_in_per_mtok"] = pin;
            if (TryNum(PriceOutBox.Text, out var pout)) provider["price_out_per_mtok"] = pout;
        }
        var mix = new JsonObject
        {
            ["scope"] = (ScopeBox.SelectedItem as ComboBoxItem)?.Tag as string ?? "flagged",
            ["repair"] = RepairBox.IsChecked == true ? 1 : 0,
        };
        if (TryNum(MaxCostBox.Text, out var cap)) mix["max_cost"] = cap;
        else if (MaxCostBox.Text.Trim().Length > 0) { problem = "Max cost must be a number of 0 or more, e.g. 0.50."; return null; }
        if (ProviderName != "anthropic")
            foreach (var box in new[] { PriceInBox, PriceOutBox })
                if (box.Text.Trim().Length > 0 && !TryNum(box.Text, out _)) { problem = "Prices must be numbers of 0 or more (dollars per million tokens)."; return null; }
        return new JsonObject { ["target"] = targets, ["transforms"] = TransformConfig(), ["mix"] = mix, ["provider"] = provider };
    }

    /// <summary>A finite, non-negative number (prices and caps).</summary>
    private static bool TryNum(string s, out double v) =>
        double.TryParse(s.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out v) && double.IsFinite(v) && v >= 0;

    private string ProviderName => (ProviderBox.SelectedItem as ComboBoxItem)?.Tag as string ?? "anthropic";

    private string BaseText => _text;

    private async void Transform_Click(object sender, RoutedEventArgs e)
    {
        if (!Ready()) return;
        if (!ConfirmReplaceResult()) return;
        var gen = _docGen;
        await Run("Applying transforms…", async () =>
        {
            var res = await _deck!.Request("transform", new JsonObject { ["text"] = BaseText, ["transforms"] = TransformConfig() });
            if (gen != _docGen) return;
            var text = res!["text"]!.GetValue<string>();
            var counts = res["rules"]!.AsArray()
                .Select(r => (Rule: r!["rule"]!.GetValue<string>(), N: r["applied"]!.GetValue<int>()))
                .Where(x => x.N > 0).ToList();
            var total = counts.Sum(c => c.N);
            var summary = total == 0
                ? "Transforms: nothing to change."
                : $"Transforms: {total} edits ({string.Join(", ", counts.Select(c => $"{RuleItem.Pretty(c.Rule)} {c.N}"))}). Free, no model used.";
            if (total == 0) { SetStatus(summary); return; }
            ClearReport();
            await ShowResult(text, summary, gen);
        });
    }

    private async void Estimate_Click(object sender, RoutedEventArgs e) => await DoMix(dryRun: true);

    /// <summary>A new run replaces the result on screen: ask first if one is waiting.</summary>
    private bool ConfirmReplaceResult() =>
        _resultText == null ||
        MessageBox.Show(this, "A result is waiting to be kept or discarded. Replace it with a new run?", "Prose Sound Deck",
            MessageBoxButton.YesNo, MessageBoxImage.Question) == MessageBoxResult.Yes;

    private async void Mix_Click(object sender, RoutedEventArgs e)
    {
        if (!Ready()) return;
        if (Preset(out var problem) == null) { SetStatus(problem!); return; }
        if (!ConfirmReplaceResult()) return;
        var cap = MaxCostBox.Text.Trim();
        var priced = ProviderName == "anthropic" || (TryNum(PriceInBox.Text, out _) && TryNum(PriceOutBox.Text, out _));
        var capped = cap.Length > 0;
        // Always ask when nothing limits the spend; otherwise as the settings say.
        if (_settings.ConfirmCost || !capped || !priced)
        {
            var spend = capped
                ? $"It is capped at ${cap}."
                : "No spending cap is set (Max cost is empty), so nothing stops it spending.";
            if (!priced) spend += " No prices are set for this provider, so the app cannot show what it cost.";
            var what = (ScopeBox.SelectedItem as ComboBoxItem)?.Tag as string == "full"
                ? "whole scenes"
                : "the flagged passages (with neighbouring paragraphs as context)";
            var r = MessageBox.Show(this, $"This sends {what} to {ProviderName} ({ModelBox.Text.Trim()}) and spends money. {spend}\n\nRun the mix? (Estimate shows the expected cost first, free.)",
                "Prose Sound Deck", MessageBoxButton.OKCancel, capped && priced ? MessageBoxImage.Question : MessageBoxImage.Warning);
            if (r != MessageBoxResult.OK) return;
        }
        await DoMix(dryRun: false);
    }

    private async Task DoMix(bool dryRun)
    {
        if (!Ready()) return;
        var preset = Preset(out var problem);
        if (preset == null) { SetStatus(problem!); return; }
        SaveSettings();
        var gen = _docGen;
        await Run(dryRun ? "Planning the mix…" : "Mixing: waiting for the model (this can take a minute or two)…", async () =>
        {
            var res = await _deck!.Request("mix", new JsonObject { ["text"] = BaseText, ["preset"] = preset, ["dry_run"] = dryRun },
                dryRun ? null : TimeSpan.FromMinutes(20));
            if (gen != _docGen) return;
            var text = res!["text"]!.GetValue<string>();
            var rep = res["report"]!;
            if (dryRun)
            {
                ShowReport(rep, text, dryRun);
                SetStatus("Estimate ready (see the panel on the right). Nothing was sent to a model.");
                return;
            }
            var kept = rep["islands"]!.AsArray().Count(f => f!["fate"]!.GetValue<string>() is "kept" or "repaired");
            if (await ShowResult(text, ResultSummary(rep), gen)) ShowReport(rep, text, dryRun);
            if (kept == 0) SetStatus("The mix kept nothing: every rewrite was rejected (see Last run).");
        });
    }

    /// <summary>"$0.012", or "unknown" when the engine could not price it.</summary>
    private static string Money(JsonNode? cost) =>
        Analysis.Num(cost) is { } c ? "$" + c.ToString("0.000", CultureInfo.InvariantCulture) : "unknown (no prices set)";

    private string ResultSummary(JsonNode rep)
    {
        var sb = new StringBuilder("Mix result: ");
        var fates = rep["islands"]!.AsArray().GroupBy(f => f!["fate"]!.GetValue<string>()).Select(g => $"{g.Count()} {g.Key.Replace('_', ' ')}");
        sb.Append(string.Join(", ", fates));
        sb.Append(" · cost " + Money(rep["actual"]?["cost"]));
        foreach (var t in rep["targets"]!.AsArray())
        {
            var sig = t!["signal"]!.GetValue<string>();
            var label = _signals.FirstOrDefault(s => s.Id == sig)?.Label ?? sig;
            var a = Analysis.Num(t["original"]);
            var f = Analysis.Num(t["final"]);
            sb.Append($" · {label} {a:0.###} → {f:0.###}{(t["met"]?.GetValue<bool>() == true ? " (target met)" : "")}");
        }
        return sb.ToString();
    }

    private void ShowReport(JsonNode rep, string outText, bool dryRun)
    {
        ReportTitle.Visibility = Visibility.Visible;
        ReportTitle.Text = dryRun ? "ESTIMATE" : "LAST RUN";
        var est = rep["estimate"];
        var act = rep["actual"];
        var sb = new StringBuilder();
        if (dryRun)
            sb.Append($"{est?["calls"]} call(s), about {est?["in_tokens"]} tokens in and {est?["out_tokens"]} out, roughly {Money(est?["cost"])} before reasoning tokens.");
        else
            sb.Append($"{act?["calls"]} call(s) ({act?["cached"]} from cache), {act?["in_tokens"]} in / {act?["out_tokens"]} out, cost {Money(act?["cost"])}.");
        foreach (var w in rep["warnings"]?.AsArray() ?? []) sb.Append("\n⚠ " + w);
        ReportSummary.Text = sb.ToString();

        var map = new OffsetMap(outText);
        var items = new List<IslandItem>();
        foreach (var f in rep["islands"]!.AsArray())
        {
            var fate = f!["fate"]!.GetValue<string>();
            var paras = f["paras"]!.AsArray();
            var span = f["span"]?.AsArray();
            var reasons = f["reasons"]!.AsArray().Select(r => r!.GetValue<string>()).ToList();
            var warnings = f["warnings"]?.AsArray().Select(r => r!.GetValue<string>()).ToList() ?? [];
            items.Add(new IslandItem
            {
                Title = $"¶{paras[0]!.GetValue<int>() + 1}–{paras[1]!.GetValue<int>() + 1}  ·  {fate.Replace('_', ' ')}",
                Detail = string.Join("\n", reasons.Concat(warnings.Select(w => "note: " + w))),
                Fill = fate switch
                {
                    "kept" or "repaired" => (Brush)FindResource("KeptBrush"),
                    "reverted" or "not_sent" or "failed" => new SolidColorBrush(Color.FromRgb(0xF6, 0xE3, 0xDC)),
                    _ => new SolidColorBrush(Color.FromRgb(0xEE, 0xEC, 0xE7)),
                },
                // An estimate's spans index the transformed text, not the text on screen.
                Start = !dryRun && span != null ? map.ToChar(span[0]!.GetValue<long>()) : -1,
                End = !dryRun && span != null ? map.ToChar(span[1]!.GetValue<long>()) : -1,
            });
        }
        IslandList.ItemsSource = items;
    }

    /// <summary>Analyse a result, then show it. Nothing is shown (and false returned) if the
    /// analysis fails or the document changed meanwhile.</summary>
    private async Task<bool> ShowResult(string text, string summary, int gen)
    {
        var signals = await AnalyseText(text);
        if (gen != _docGen) return false;
        _resultText = text;
        _resultSignals = signals;
        // Which paragraphs changed (paragraph-level alignment).
        var before = Paragraphs(_text).Select(p => _text[p.Item1..p.Item2]).ToList();
        var after = Paragraphs(text).Select(p => text[p.Item1..p.Item2]).ToList();
        (_changedParas, _originalParas) = Diff.ChangedParagraphs(before, after);
        ResultText.Text = summary + (_changedParas.Count > 0 ? $"  ·  {_changedParas.Count} paragraphs changed (hover one to see the original)" : "");
        ResultBar.Visibility = Visibility.Visible;
        LegendKept.Visibility = Visibility.Visible;
        ShowOriginal.IsChecked = false;
        Render();
        SetStatus(summary);
        return true;
    }

    private void ShowOriginal_Changed(object sender, RoutedEventArgs e) => RenderDoc();

    private void KeepResult_Click(object sender, RoutedEventArgs e)
    {
        if (_resultText == null || _busy) return;
        AdoptResult();
        _dirty = true;
        DocTitle.Text = (_path != null ? Path.GetFileName(_path) : "Untitled") + " (changed, not saved)";
        SetStatus("Result kept. Save as… to write it to a file.");
    }

    /// <summary>The result becomes the document, with the analysis already made for it, and is
    /// shown at once (whatever "Show original" was set to).</summary>
    private void AdoptResult()
    {
        _docGen++;
        _text = _resultText!;
        _signals = _resultSignals ?? [];
        ClearResult();
        ClearReport();
        _cursor = null;
        RebuildRows();
        Render();
    }

    private void DiscardResult_Click(object sender, RoutedEventArgs e)
    {
        if (_busy) return;
        ClearResult();
        ClearReport();
        Render();
        SetStatus("Result discarded.");
    }

    private void ClearReport()
    {
        ReportTitle.Visibility = Visibility.Collapsed;
        ReportSummary.Text = "";
        IslandList.ItemsSource = null;
    }

    private void ClearResult()
    {
        _resultText = null;
        _resultSignals = null;
        _changedParas = [];
        _originalParas = [];
        ResultBar.Visibility = Visibility.Collapsed;
        LegendKept.Visibility = Visibility.Collapsed;
    }

    // ------------------------------------------------------------------------------------------
    // Settings and helpers
    // ------------------------------------------------------------------------------------------

    private void ProviderBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!IsInitialized) return;
        var name = ProviderName;
        var other = name != "anthropic";
        PriceLabel.Visibility = PriceRow.Visibility = other ? Visibility.Visible : Visibility.Collapsed;
        if (_settings.Models.TryGetValue(name, out var m)) ModelBox.Text = m;
        else ModelBox.Text = name switch { "anthropic" => "claude-opus-5-5", "openrouter" => "z-ai/glm-5.4", _ => "" };
        if (_settings.Prices.TryGetValue(name, out var p) && p is { Length: >= 2 }) { PriceInBox.Text = p[0] ?? ""; PriceOutBox.Text = p[1] ?? ""; }
        else { PriceInBox.Text = PriceOutBox.Text = ""; }
    }

    private void ApplySettings()
    {
        SelectTag(ProviderBox, _settings.Provider);
        ProviderBox_SelectionChanged(this, null!);
        foreach (ComboBoxItem it in EffortBox.Items) it.IsSelected = (string)it.Content == _settings.Effort;
        SelectTag(ScopeBox, _settings.Scope);
        MaxCostBox.Text = _settings.MaxCost;
        RepairBox.IsChecked = _settings.Repair;
    }

    private static void SelectTag(ComboBox box, string tag)
    {
        foreach (ComboBoxItem it in box.Items) if ((string)it.Tag == tag) { box.SelectedItem = it; return; }
    }

    private void SaveSettings()
    {
        _settings.Provider = ProviderName;
        _settings.Models[ProviderName] = ModelBox.Text.Trim();
        if (ProviderName != "anthropic") _settings.Prices[ProviderName] = [PriceInBox.Text.Trim(), PriceOutBox.Text.Trim()];
        _settings.Effort = (EffortBox.SelectedItem as ComboBoxItem)?.Content as string ?? "low";
        _settings.Scope = (ScopeBox.SelectedItem as ComboBoxItem)?.Tag as string ?? "flagged";
        _settings.MaxCost = MaxCostBox.Text.Trim();
        _settings.Repair = RepairBox.IsChecked == true;
        foreach (var r in _rules) _settings.Rules[r.Id] = r.On;
        _settings.Save();
    }

    private bool Ready()
    {
        if (_busy) { SetStatus("Already working: wait for the current run to finish."); return false; }
        // An engine that stopped (or was stopped after a timeout) is restarted on demand.
        if (_deck is { IsClosed: true })
        {
            _deck.Dispose();
            _deck = null;
        }
        if (_deck == null)
        {
            try { _deck = DeckClient.Start(DeckClient.FindEngine(), _settings.PosModel); }
            catch (Exception ex) { SetStatus("The engine is not running: " + ex.Message); return false; }
        }
        if (_text.Length == 0) { SetStatus("Open a chapter first."); return false; }
        return true;
    }

    private async Task Run(string message, Func<Task> work)
    {
        if (_busy) { SetStatus("Already working: wait for the current run to finish."); return; }
        _busy = true;
        SetStatus(message);
        Busy.Visibility = Visibility.Visible;
        SetEnabled(false);
        try { await work(); }
        catch (Exception ex) { SetStatus("Error: " + ex.Message); }
        finally
        {
            _busy = false;
            Busy.Visibility = Visibility.Hidden;
            SetEnabled(true);
        }
    }

    private void SetEnabled(bool on) =>
        TransformBtn.IsEnabled = EstimateBtn.IsEnabled = MixBtn.IsEnabled = OpenBtn.IsEnabled = KeepBtn.IsEnabled = DiscardBtn.IsEnabled = on;

    private void SetStatus(string s) => Status.Text = s;
}

public sealed class SignalRow(SignalInfo info) : INotifyPropertyChanged
{
    public SignalInfo Info { get; } = info;
    public string Label => Info.Label;
    public string Family => Info.FamilyLabel;
    private string _badge = "";
    public string Badge { get => _badge; set { _badge = value; PropertyChanged?.Invoke(this, new(nameof(Badge))); } }
    public event PropertyChangedEventHandler? PropertyChanged;
}

public sealed class RuleItem
{
    public required string Id { get; init; }
    public required bool Safe { get; init; }
    public required string Description { get; init; }
    public bool On { get; set; }
    public string Label => Pretty(Id);
    public string Kind => Safe ? "  safe" : "  opinionated";

    public static string Pretty(string id) => id switch
    {
        "typo.whitespace" => "Tidy whitespace",
        "typo.dashes_ellipses" => "Dashes and ellipses",
        "typo.curly_quotes" => "Curly quotes",
        "lex.phrase_map" => "Phrase table",
        "lex.contractions" => "Contractions",
        "tag.said_bookism" => "Fancy tags → said",
        "tag.drop_adverb" => "Drop adverb after said",
        "punct.parens_to_dashes" => "Brackets → dashes",
        "para.split_speaker" => "New paragraph per speaker",
        "para.split_long" => "Split long paragraphs",
        _ => id,
    };
}

public sealed class IslandItem
{
    public required string Title { get; init; }
    public required string Detail { get; init; }
    public required Brush Fill { get; init; }
    public int Start { get; init; }
    public int End { get; init; }
    public string Hint => Start >= 0
        ? "Select to show this passage in the result."
        : "An estimate's passages are planned, not yet written; run the mix to see them.";
}
