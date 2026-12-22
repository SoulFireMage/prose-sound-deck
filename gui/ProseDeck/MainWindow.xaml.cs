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
        // A free preview takes a moment: wait for it, so the review and result prompts below run.
        if (_previewing)
        {
            e.Cancel = true;
            SetStatus("Previewing your choices: close again in a moment.");
            return;
        }
        // The review's patches can be saved whatever is running.
        if (!ConfirmDropReview()) { e.Cancel = true; return; }
        if (_busy &&
            Ask("A run is still in progress; its result will be lost. Close anyway?", "Prose Sound Deck",
                MessageBoxButton.YesNo, MessageBoxImage.Warning) != MessageBoxResult.Yes)
        {
            e.Cancel = true;
            return;
        }
        // Ask about each unsaved version by name, the result first (also while a run goes on:
        // what is already on screen is the user's). Saving the result here does not adopt it, so
        // the text is still asked about.
        if (_resultText != null)
        {
            var shown = _resultText;
            var r = Ask("A result is waiting to be kept or discarded.\n\nSave the RESULT to a file before closing?",
                "Prose Sound Deck", MessageBoxButton.YesNoCancel, MessageBoxImage.Warning);
            // The answer is about the result asked about.
            if (!ReferenceEquals(_resultText, shown)) { e.Cancel = true; SetStatus("The result changed while you were asked about it: close again to be asked about the new one."); return; }
            if (r == MessageBoxResult.Cancel || (r == MessageBoxResult.Yes && !SaveVersion(result: true, reviewAsked: true, adopt: false))) { e.Cancel = true; return; }
        }
        if (_dirty)
        {
            var r = Ask("The text has changes that are not saved.\n\nSave the TEXT to a file before closing?",
                "Prose Sound Deck", MessageBoxButton.YesNoCancel, MessageBoxImage.Warning);
            if (r == MessageBoxResult.Cancel || (r == MessageBoxResult.Yes && !SaveVersion(result: false))) { e.Cancel = true; return; }
        }
        // Last: a review that arrived while any of those questions was open is asked about too.
        while (_review != null && !_reviewSaved && !ReferenceEquals(_review, _reviewDropped))
            if (!ConfirmDropReview()) { e.Cancel = true; return; }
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
        if (Modal(() => dlg.ShowDialog(this)) == true) await OpenFile(dlg.FileName);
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
        if (!ConfirmDropReview()) return;
        string text;
        bool replayable;
        string? why = null;
        try
        {
            // Text that is neither UTF-8 nor marked as UTF-16 would be read with replacement
            // characters, and saving it would damage the original: refuse it.
            var bytes = File.ReadAllBytes(path);
            // Read strictly, from these same bytes (one read): UTF-8 (a byte-order mark allowed),
            // or UTF-16 marked by its byte-order mark. Anything else (UTF-32, a legacy code page,
            // damaged UTF-16) would be read with replacement characters, and saving it would
            // damage the original: refuse it.
            var utf32 = bytes.Length >= 4 && ((bytes[0] == 0xFF && bytes[1] == 0xFE && bytes[2] == 0 && bytes[3] == 0) || (bytes[0] == 0 && bytes[1] == 0 && bytes[2] == 0xFE && bytes[3] == 0xFF));
            var utf16 = !utf32 && bytes.Length >= 2 && ((bytes[0] == 0xFF && bytes[1] == 0xFE) || (bytes[0] == 0xFE && bytes[1] == 0xFF));
            var raw = utf32 ? null : utf16 ? StrictUtf16(bytes) : StrictUtf8(bytes);
            if (raw == null)
            {
                SetStatus("Could not open the file: it is not UTF-8 (or UTF-16) text. Save it as UTF-8 in your editor first.");
                return;
            }
            // Every line ending becomes "\n" (a lone "\r" too).
            text = raw.Replace("\r\n", "\n").Replace('\r', '\n');
            // deck apply reads UTF-8 (with or without a byte-order mark) and takes the file as it
            // is, or with every line ending "\r\n" (it then restores them); anything else
            // (another encoding, mixed endings, a lone "\r") it would refuse.
            var crlf = (raw.Length - raw.Replace("\r\n", "").Length) / 2;
            var cr = raw.Count(c => c == '\r');
            replayable = !utf16 && cr == crlf && (crlf == 0 || crlf == raw.Count(c => c == '\n'));
            if (utf16) why = "it is saved as UTF-16";
            else if (!replayable) why = "its line endings are mixed";
        }
        catch (Exception ex)
        {
            SetStatus("Could not open the file: " + ex.Message);
            return;
        }
        EndReview();
        _docGen++;
        _text = text;
        _path = path;
        _diskReplayable = replayable;
        _diskWhy = why;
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

    /// <summary>Bytes as UTF-8 (a UTF-8 byte-order mark dropped), or null if they are not valid UTF-8.</summary>
    private static string? StrictUtf8(byte[] bytes)
    {
        var skip = bytes.Length >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF ? 3 : 0;
        try { return new UTF8Encoding(false, true).GetString(bytes, skip, bytes.Length - skip); }
        catch (DecoderFallbackException) { return null; }
    }

    /// <summary>Bytes marked UTF-16 (either order) as text, or null if any of it is not valid UTF-16.</summary>
    private static string? StrictUtf16(byte[] bytes)
    {
        if ((bytes.Length - 2) % 2 != 0) return null;
        var big = bytes[0] == 0xFE;
        try { return new UnicodeEncoding(big, false, true).GetString(bytes, 2, bytes.Length - 2); }
        catch (DecoderFallbackException) { return null; }
    }

    private bool ConfirmDiscard() =>
        Ask("The text on screen has changes that are not saved (or a result is waiting). Open another file anyway?", "Prose Sound Deck",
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
    private bool SaveVersion(bool result, bool reviewAsked = false, bool adopt = true)
    {
        if (result && _resultText == null) return false;
        if (result && !ReviewResultCurrent()) return false;
        if (result && !reviewAsked && !ConfirmDropReview()) return false;
        var text = result ? _resultText! : _text;
        if (text.Length == 0) return false;
        var dlg = new SaveFileDialog
        {
            Title = result ? "Save the result" : "Save the text",
            Filter = "Markdown|*.md|Text|*.txt|All files|*.*",
            FileName = _path == null ? "chapter.md" : Path.GetFileNameWithoutExtension(_path) + (result ? "-mixed" : "") + Path.GetExtension(_path),
        };
        if (_path != null) dlg.InitialDirectory = Path.GetDirectoryName(_path);
        if (Modal(() => dlg.ShowDialog(this)) != true) return false;
        if (result && !ReferenceEquals(text, _resultText)) { SetStatus("The result changed while the dialog was open: save again."); return false; }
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
        // When closing, the result is written as a copy: the text stays the document, still unsaved.
        if (result && !adopt) { SetStatus("Saved the result to " + dlg.FileName); return true; }
        if (result) AdoptResult();
        _dirty = false;
        _diskReplayable = true;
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
        // Experimental signals are measured only: the engine refuses them as mix targets.
        if (_selected.Status == "experimental")
        {
            TargetSlider.IsEnabled = false;
            TargetLabel.Text = Pretty(key) + " · experimental: measured only, not a mix target yet";
            TargetValue.Text = "—";
            return;
        }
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
        if (SelectedModel is not { } model) { problem = "Choose a model first."; return null; }
        if (_catalogueLoading.Contains(ProviderName)) { problem = "Still getting the model list and its prices: try again in a moment."; return null; }
        if (PriceInBox.Text.Trim().Length > 0 != PriceOutBox.Text.Trim().Length > 0) { problem = "Enter both prices ($ per million tokens in and out), or neither."; return null; }
        // The engine has its own prices for Anthropic's models.
        if (ProviderName != "anthropic" && MaxCostBox.Text.Trim().Length > 0 && (!TryNum(PriceInBox.Text, out _) || !TryNum(PriceOutBox.Text, out _)))
        { problem = "A cost cap needs both prices for this provider ($ per million tokens in and out), or clear Max cost."; return null; }
        if (TryNum(MaxCostBox.Text, out var zcap) && zcap > 0 && TryNum(PriceInBox.Text, out var zin) && TryNum(PriceOutBox.Text, out var zout) && zin == 0 && zout == 0)
        { problem = "Prices of 0 would make every call look free, so the cost cap could not stop anything: enter the real prices, or clear Max cost (the app then asks before each run)."; return null; }
        var provider = new JsonObject
        {
            ["name"] = ProviderName,
            ["model"] = model.Id,
        };
        // Nothing is selected for a model that takes no effort setting.
        if ((EffortBox.SelectedItem as ComboBoxItem)?.Content is string effort) provider["effort"] = effort;
        if (TryNum(PriceInBox.Text, out var pin)) provider["price_in_per_mtok"] = pin;
        if (TryNum(PriceOutBox.Text, out var pout)) provider["price_out_per_mtok"] = pout;
        var mix = new JsonObject
        {
            ["scope"] = (ScopeBox.SelectedItem as ComboBoxItem)?.Tag as string ?? "flagged",
            ["repair"] = RepairBox.IsChecked == true ? 1 : 0,
        };
        if (ReviewMode)
        {
            mix["mode"] = "review";
            mix["candidates"] = Candidates;
            mix["repair"] = 0;
        }
        if (TryNum(MaxCostBox.Text, out var cap)) mix["max_cost"] = cap;
        else if (MaxCostBox.Text.Trim().Length > 0) { problem = "Max cost must be a number of 0 or more, e.g. 0.50."; return null; }
        foreach (var box in new[] { PriceInBox, PriceOutBox })
            if (box.Text.Trim().Length > 0 && !TryNum(box.Text, out _)) { problem = "Prices must be numbers of 0 or more (dollars per million tokens)."; return null; }
        return new JsonObject { ["target"] = targets, ["transforms"] = TransformConfig(), ["mix"] = mix, ["provider"] = provider };
    }

    /// <summary>A finite, non-negative number (prices and caps).</summary>
    private static bool TryNum(string s, out double v) =>
        double.TryParse(s.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out v) && double.IsFinite(v) && v >= 0;

    private string AccountName => ProviderName switch { "anthropic" => "Anthropic", "openai" => "OpenAI", _ => "OpenRouter" };

    private string ProviderName => (ProviderBox.SelectedItem as ComboBoxItem)?.Tag as string ?? "anthropic";

    private string BaseText => _text;

    private async void Transform_Click(object sender, RoutedEventArgs e)
    {
        if (!Ready()) return;
        if (!ConfirmReplaceResult()) return;
        if (!ConfirmDropReview()) return;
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
            if (await ShowResult(text, summary, gen)) EndReview();
        });
    }

    private async void Estimate_Click(object sender, RoutedEventArgs e) => await DoMix(dryRun: true);

    /// <summary>A new run replaces the result on screen: ask first if one is waiting.</summary>
    private bool ConfirmReplaceResult() =>
        _resultText == null ||
        Ask("A result is waiting to be kept or discarded. Replace it with a new run?", "Prose Sound Deck",
            MessageBoxButton.YesNo, MessageBoxImage.Question) == MessageBoxResult.Yes;

    private async void Mix_Click(object sender, RoutedEventArgs e)
    {
        if (!Ready()) return;
        if (!ConfirmReplaceResult()) return;
        if (!ConfirmDropReview()) return;
        // What is confirmed below is exactly what is sent.
        if (Preset(out var problem) is not { } preset) { SetStatus(problem!); return; }
        var cap = MaxCostBox.Text.Trim();
        var priced = TryNum(PriceInBox.Text, out _) && TryNum(PriceOutBox.Text, out _);
        var capped = cap.Length > 0;
        // Always ask when nothing limits the spend; otherwise as the settings say.
        if (_settings.ConfirmCost || !capped || !priced)
        {
            var spend = capped
                ? $"It is capped at ${cap}."
                : "No spending cap is set (Max cost is empty), so nothing stops it spending.";
            if (!priced) spend += " The app has no current price for this model, so it may not be able to show what it cost.";
            var rate = TryNum(PriceInBox.Text, out var rin) && TryNum(PriceOutBox.Text, out var rout)
                ? $"The model costs {ModelChoice.Money(rin)} in and {ModelChoice.Money(rout)} out per million tokens. "
                : "";
            var what = (ScopeBox.SelectedItem as ComboBoxItem)?.Tag as string == "full"
                ? "whole scenes"
                : "the flagged passages (with neighbouring paragraphs as context)";
            if (ReviewMode) what += $", asking for {Candidates} different rewrites of each plus a meaning check on the best two,";
            var r = Ask($"This sends {what} to {SelectedModel?.Name}, billed by {AccountName}, and spends money. {rate}{spend}\n\n{(ReviewMode ? "Run the review?" : "Run the mix?")} (Estimate shows the expected cost first, free.)",
                "Prose Sound Deck", MessageBoxButton.OKCancel, capped && priced ? MessageBoxImage.Question : MessageBoxImage.Warning);
            if (r != MessageBoxResult.OK) return;
        }
        await DoMix(dryRun: false, preset);
    }

    private async Task DoMix(bool dryRun, JsonObject? preset = null)
    {
        if (!Ready()) return;
        string? problem = null;
        preset ??= Preset(out problem);
        if (preset == null) { SetStatus(problem!); return; }
        SaveSettings();
        if (ReviewMode) { await DoReview(preset, dryRun); return; }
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
            // The one-shot result replaces an open review's preview, once it is shown.
            if (await ShowResult(text, ResultSummary(rep), gen)) { EndReview(); ShowReport(rep, text, dryRun); }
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
    private async Task<bool> ShowResult(string text, string summary, int gen, Func<bool>? still = null)
    {
        var signals = await AnalyseText(text);
        if (gen != _docGen || still?.Invoke() == false) return false;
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
        if (!ReviewResultCurrent() || !ConfirmDropReview()) return;
        AdoptResult();
        _dirty = true;
        DocTitle.Text = (_path != null ? Path.GetFileName(_path) : "Untitled") + " (changed, not saved)";
        SetStatus("Result kept. Save as… to write it to a file.");
    }

    /// <summary>The result becomes the document, with the analysis already made for it, and is
    /// shown at once (whatever "Show original" was set to).</summary>
    private void AdoptResult()
    {
        EndReview();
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
        // In a review, the result is its preview: discarding it closes the review.
        if (_review != null)
        {
            if (!ConfirmDropReview()) return;
            EndReview();
        }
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
    // Review: several candidates per passage, chosen one by one
    // ------------------------------------------------------------------------------------------

    private JsonNode? _review;          // the patch set (deck-patches/1)
    private string _reviewText = "";    // the text it was made for
    private int _reviewGen = -1;
    private bool _reviewSaved;
    private bool _previewQueued, _previewAgain, _buildingReview, _previewing;
    /// <summary>Bumped on every change of choice; the result on screen is the preview of
    /// revision _shownRev, and only a preview of the latest may be kept or saved.</summary>
    private int _choiceRev, _shownRev = -1, _previewEpoch, _queuedEpoch;
    /// <summary>The review the user chose not to save (asked once when closing).</summary>
    private JsonNode? _reviewDropped;
    /// <summary>Whether the file on disk holds the text in a form deck apply accepts.</summary>
    private bool _diskReplayable = true;
    private string? _diskWhy;

    private int _modal;

    /// <summary>Runs a dialog. Its message loop would otherwise run a queued preview in the
    /// middle of the handler that opened it; the preview waits until the dialog closes.</summary>
    private T Modal<T>(Func<T> show)
    {
        _modal++;
        try { return show(); }
        finally
        {
            _modal--;
            if (_modal == 0 && _previewAgain && _review != null && !_busy) { _previewAgain = false; QueuePreview(); }
        }
    }

    private MessageBoxResult Ask(string text, string caption, MessageBoxButton buttons, MessageBoxImage icon) =>
        Modal(() => MessageBox.Show(this, text, caption, buttons, icon));

    private void ChoiceChanged()
    {
        if (_buildingReview) return;
        _choiceRev++;
        foreach (var isl in _reviewIslands) isl.Status = "";
        QueuePreview();
    }

    /// <summary>In a review, the result on screen must be the preview of the current choices.</summary>
    private bool ReviewResultCurrent()
    {
        if (_review == null || _shownRev == _choiceRev) return true;
        SetStatus("The preview is catching up with your latest choice: try again in a moment.");
        if (!_busy) QueuePreview();
        return false;
    }
    private List<ReviewIsland> _reviewIslands = [];
    private List<ReviewTransform> _reviewTransforms = [];

    private bool ReviewMode => ReviewBox.IsChecked == true;
    private int Candidates => int.TryParse((CandidatesBox.SelectedItem as ComboBoxItem)?.Content as string, out var n) ? Math.Clamp(n, 1, 6) : 4;

    private void ReviewBox_Changed(object sender, RoutedEventArgs e)
    {
        var on = ReviewMode;
        CandidatesLabel.Visibility = CandidatesBox.Visibility = on ? Visibility.Visible : Visibility.Collapsed;
        RepairBox.IsEnabled = !on;
        MixBtn.Content = on ? "Review" : "Mix";
        MixBtn.ToolTip = on
            ? "Transforms, then several candidate rewrites of each passage that misses the targets, for you to choose from."
            : "Transforms, then one model pass on the paragraphs that miss the targets.";
    }

    private async Task DoReview(JsonObject preset, bool dryRun)
    {
        var gen = _docGen;
        var text = BaseText;
        var installed = false;
        await Run(dryRun ? "Planning the review…" : "Reviewing: asking for several rewrites of each passage (this can take several minutes)…", async () =>
        {
            var res = await _deck!.Request("mix", new JsonObject { ["text"] = text, ["preset"] = preset, ["dry_run"] = dryRun },
                dryRun ? null : TimeSpan.FromMinutes(45));
            if (gen != _docGen) return;
            if (dryRun)
            {
                ClearReport();
                ReportTitle.Visibility = Visibility.Visible;
                ReportTitle.Text = "ESTIMATE (REVIEW)";
                var est = res!["estimate"];
                var sb = new StringBuilder($"{est?["calls"]} call(s) at most ({Candidates} rewrites per batch, plus meaning checks), about {est?["in_tokens"]} tokens in and {est?["out_tokens"]} out, roughly {Money(est?["cost"])} before reasoning tokens.");
                foreach (var w in res["patches"]?["warnings"]?.AsArray() ?? []) sb.Append("\n⚠ " + w);
                ReportSummary.Text = sb.ToString();
                SetStatus("Estimate ready (see the panel on the right). Nothing was sent to a model.");
                return;
            }
            ShowReview(res!, text, gen);
            installed = true;
        });
        if (installed && _review != null && _reviewGen == _docGen) QueuePreview();
    }

    private void ShowReview(JsonNode res, string text, int gen)
    {
        ClearResult();
        ClearReport();
        Render();
        _review = res["patches"]!.DeepClone();
        _reviewText = text;
        _reviewGen = gen;
        _choiceRev++;
        _previewAgain = false; // work queued for the review this one replaces
        _reviewDropped = null;
        _buildingReview = true;
        try
        {
            var set = _review;
            _reviewTransforms = (set["transforms"]?.AsArray() ?? [])
                .Select(t => new ReviewTransform
                {
                    Rule = t!["rule"]!.GetValue<string>(),
                    Label = $"{RuleItem.Pretty(t["rule"]!.GetValue<string>())} ({t["edits"]} edit{(t["edits"]!.GetValue<int>() == 1 ? "" : "s")})",
                    Tip = NullIfEmpty(string.Join("\n", (t["examples"]?.AsArray() ?? []).Select(x => $"{Shorten(x![0]!.GetValue<string>(), 60)}  →  {Shorten(x[1]!.GetValue<string>(), 60)}"))),
                    On = true,
                    Changed = ChoiceChanged,
                })
                .ToList();
            var patches = (set["patches"]?.AsArray() ?? []).Select(p => p!).ToList();
            var rejected = (set["rejected"]?.AsArray() ?? []).Select(r => r!).ToList();
            var numbers = patches.Select(p => p["island"]!.GetValue<int>()).Concat(rejected.Select(r => r["island"]!.GetValue<int>())).Distinct().Order();
            _reviewIslands = [];
            foreach (var n in numbers)
            {
                var ps = patches.Where(p => p["island"]!.GetValue<int>() == n).OrderBy(p => p["rank"]!.GetValue<int>()).ToList();
                var rj = rejected.Where(r => r["island"]!.GetValue<int>() == n).ToList();
                var group = $"island{n}";
                var choices = new List<ReviewChoice>
                {
                    new() { Group = group, Label = "Keep the original", Tip = "Leave this passage as it is.", Changed = ChoiceChanged },
                };
                foreach (var p in ps)
                {
                    var judge = p["judge"];
                    string verdict = judge == null ? "not checked by the judge"
                        : judge["keeps_meaning"]?.GetValue<bool>() == true ? "judge: meaning kept"
                        : "judge: " + string.Join("; ", (judge["issues"]?.AsArray() ?? []).Select(i => $"{i!["kind"]} ({i["note"]})").DefaultIfEmpty("meaning changed"));
                    var warnings = (p["warnings"]?.AsArray() ?? []).Select(w => "note: " + w).ToList();
                    choices.Add(new ReviewChoice
                    {
                        Id = p["id"]!.GetValue<string>(),
                        Group = group,
                        Label = $"{p["id"]} · {p["approach"]} · score {Analysis.Num(p["objective_delta"]) ?? 0:+0.000;-0.000;0.000}",
                        Detail = string.Join("\n", warnings.Prepend(verdict)),
                        Tip = Shorten(p["replacement"]!.GetValue<string>(), 1500),
                        Replacement = p["replacement"]!.GetValue<string>(),
                        Refused = judge != null && judge["keeps_meaning"]?.GetValue<bool>() != true,
                        Changed = ChoiceChanged,
                    });
                }
                // The best candidate the judge did not object to; else the original.
                (choices.Skip(1).FirstOrDefault(c => !c.Refused) ?? choices[0]).SetQuietly(true);
                var first = ps.FirstOrDefault();
                var paras = first?["paras"]?.AsArray();
                var where = paras != null ? $" (¶{paras[0]}–{paras[1]})" : "";
                var note = ps.Count == 0
                    ? "No candidate passed the checks; the original stays."
                    : $"{ps.Count} candidate{(ps.Count == 1 ? "" : "s")}, best first (a lower score is better)";
                if (rj.Count > 0)
                {
                    note += $" · {rj.Count} refused by the checks";
                    if (ps.Count == 0)
                        note += ":\n" + string.Join("\n", rj.Select(r => $"{r["approach"]}: {string.Join("; ", (r["reasons"]?.AsArray() ?? []).Select(x => x!.GetValue<string>()))}"));
                }
                _reviewIslands.Add(new ReviewIsland
                {
                    Number = n,
                    Title = $"Passage {n}{where}",
                    Note = note,
                    Fill = ps.Count == 0 ? new SolidColorBrush(Color.FromRgb(0xF6, 0xE3, 0xDC)) : new SolidColorBrush(Color.FromRgb(0xEE, 0xEC, 0xE7)),
                    Choices = choices,
                    Expected = first?["expected"]?.GetValue<string>(),
                });
            }
            // A review with no candidates holds nothing paid for.
            _reviewSaved = patches.Count == 0;
            ReviewTransformList.ItemsSource = _reviewTransforms;
            ReviewTransformsTitle.Visibility = _reviewTransforms.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
            ReviewIslandList.ItemsSource = _reviewIslands;
            var act = res["actual"];
            var cost = act?["calls"]?.GetValue<int>() == 0 && act?["cost"] == null ? "$0.000" : Money(act?["cost"]);
            var sb = new StringBuilder($"{act?["calls"]} call(s) ({act?["cached"]} from cache), cost {cost}. Pick a rewrite for each passage (or keep the original); the text previews your choice at once, free.");
            foreach (var w in set["warnings"]?.AsArray() ?? []) sb.Append("\n⚠ " + w);
            ReviewSummary.Text = sb.ToString();
            ReviewPanel.Visibility = Visibility.Visible;
            SetStatus($"Review ready: {patches.Count} candidate rewrites for {_reviewIslands.Count} passages. Choose on the right; Keep result when it reads right.");
        }
        finally { _buildingReview = false; }
    }

    private static string? NullIfEmpty(string s) => s.Length == 0 ? null : s;

    private static string Shorten(string s, int n) => s.Length <= n ? s : s[..n] + "…";

    /// <summary>Preview the current choices once the clicks settle (one radio click changes two
    /// choices).</summary>
    private void QueuePreview()
    {
        // A callback queued before a failure does nothing, so it does not block a new one.
        if (_buildingReview || _review == null || (_previewQueued && _queuedEpoch == _previewEpoch)) return;
        _previewQueued = true;
        var epoch = _queuedEpoch = _previewEpoch;
        Dispatcher.BeginInvoke(async () =>
        {
            if (epoch != _previewEpoch) return; // a run failed since: its message stays
            _previewQueued = false;
            if (_modal > 0) { _previewAgain = true; return; }
            try { await Preview(); }
            catch (Exception ex) { SetStatus("Error: " + ex.Message); }
        }, System.Windows.Threading.DispatcherPriority.Background);
    }

    private async Task Preview()
    {
        if (_review == null || _reviewGen != _docGen) return;
        if (_busy) { _previewAgain = true; return; }
        if (!Ready()) return; // also restarts an engine that stopped
        var rev = _choiceRev;
        var review = _review;
        var accept = new JsonArray();
        if (_reviewTransforms.Count > 0 && _reviewTransforms.All(t => t.On)) accept.Add("T:*");
        else foreach (var t in _reviewTransforms.Where(t => t.On)) accept.Add("T:" + t.Rule);
        foreach (var isl in _reviewIslands)
            if (isl.Choices.FirstOrDefault(c => c.On)?.Id is { } id) accept.Add(id);
        var gen = _docGen;
        _previewing = true;
        try
        {
            await Run("Previewing your choices (free, no model)…", async () =>
            {
                var res = await _deck!.Request("apply", new JsonObject { ["text"] = _reviewText, ["patches"] = review.DeepClone(), ["accept"] = accept });
                if (gen != _docGen || _review != review) return;
                // A newer choice was made meanwhile: preview that instead.
                if (rev != _choiceRev) { _previewAgain = true; return; }
                var text = res!["text"]!.GetValue<string>();
                var rep = res["report"]!;
                // Each passage says whether its choice went in, and if not, why (once shown).
                var skipped = rep["skipped"]?.AsObject();
                void Statuses()
                {
                    foreach (var isl in _reviewIslands)
                    {
                        var id = isl.Choices.FirstOrDefault(c => c.On)?.Id;
                        isl.Status = id != null && skipped?[id] is { } why ? $"Not applied: {why}" : "";
                    }
                }
                var applied = rep["applied"]?.AsArray().Count ?? 0;
                var transforms = rep["transforms"]?.AsArray().Count ?? 0;
                var sb = new StringBuilder($"Review choice: {applied} rewrite(s), {transforms} free change(s)");
                foreach (var t in rep["targets"]?.AsArray() ?? [])
                {
                    var sig = t!["signal"]!.GetValue<string>();
                    var label = _signals.FirstOrDefault(s => s.Id == sig)?.Label ?? sig;
                    sb.Append($" · {label} {Analysis.Num(t["before"]):0.###} → {Analysis.Num(t["after"]):0.###}{(t["met"]?.GetValue<bool>() == true ? " (target met)" : "")}");
                }
                var notes = new List<string>();
                foreach (var kv in rep["skipped"]?.AsObject() ?? []) notes.Add($"{kv.Key} skipped: {kv.Value}");
                foreach (var w in rep["warnings"]?.AsArray() ?? []) notes.Add(w!.GetValue<string>());
                if (text == _text)
                {
                    ClearResult();
                    Render();
                    _shownRev = rev;
                    Statuses();
                    SetStatus(sb + " · no change from the text." + (notes.Count > 0 ? " " + string.Join(" ", notes) : ""));
                    return;
                }
                // Shown only if, after the analysis, the review and the choices are still these.
                if (!await ShowResult(text, sb.ToString(), gen, () => _review == review && rev == _choiceRev))
                {
                    if (_review == review) _previewAgain = true;
                    return;
                }
                _shownRev = rev;
                Statuses();
                if (notes.Count > 0) SetStatus(sb + " · " + string.Join(" ", notes));
            });
        }
        finally { _previewing = false; }
    }

    private void ReviewShow_Click(object sender, RoutedEventArgs e)
    {
        if ((sender as FrameworkElement)?.Tag is not ReviewIsland isl) return;
        var text = _resultText ?? _text;
        var chosen = isl.Choices.FirstOrDefault(c => c.On);
        var find = chosen?.Replacement ?? isl.Expected;
        if (string.IsNullOrEmpty(find)) { SetStatus($"{isl.Title}: no rewrite passed the checks, so there is nothing to show."); return; }
        var at = text.IndexOf(find, StringComparison.Ordinal);
        if (at < 0) { SetStatus($"{isl.Title}: not found in the text on screen (it reads differently with the free changes chosen)."); return; }
        if (ShowOriginal.IsChecked == true) ShowOriginal.IsChecked = false;
        SelectRange(at, at + find.Length);
        var again = text.IndexOf(find, at + 1, StringComparison.Ordinal) >= 0;
        SetStatus(isl.Title + (again ? " (the same text appears more than once; this is the first)" : ""));
    }

    private void SavePatches_Click(object sender, RoutedEventArgs e) => SavePatches();

    private bool SavePatches()
    {
        // The review as it is now: one that ends or is replaced while the dialog is open is not it.
        var review = _review;
        if (review == null) return false;
        var dlg = new SaveFileDialog
        {
            Title = "Save the review's patches",
            Filter = "Patch set (JSON)|*.json|All files|*.*",
            FileName = (_path == null ? "chapter" : Path.GetFileNameWithoutExtension(_path)) + "-patches.json",
        };
        if (_path != null) dlg.InitialDirectory = Path.GetDirectoryName(_path);
        if (Modal(() => dlg.ShowDialog(this)) != true) return false;
        // Never over the chapter, nor the app's settings or keys (by file, not by name: a link or
        // a junction is the same file).
        if ((_path != null && FileIdentity.Same(dlg.FileName, _path))
            || FileIdentity.Inside(dlg.FileName, Settings.Home) || FileIdentity.Inside(dlg.FileName, Settings.DefaultHome))
        {
            SetStatus("Choose another name: the patches would replace the chapter or one of the app's own files.");
            return false;
        }
        try
        {
            WriteAtomically(dlg.FileName, review.ToJsonString(new System.Text.Json.JsonSerializerOptions { WriteIndented = true }));
        }
        catch (Exception ex)
        {
            SetStatus("Could not save the patches: " + ex.Message);
            return false;
        }
        if (!ReferenceEquals(_review, review))
        {
            SetStatus("Patches saved to " + dlg.FileName + (_review == null
                ? ", but that review closed while the dialog was open."
                : ", but that review was replaced while the dialog was open: the one on screen is not saved."));
            return false;
        }
        _reviewSaved = true;
        SetStatus("Patches saved to " + dlg.FileName + ". deck apply can use them on the same chapter text.");
        // They only apply to the text they were made from: if no file holds it in a form deck apply
        // accepts (unsaved, or mixed line endings on disk), offer to save it; cancelling that
        // stops whatever asked for the patches to be saved.
        if ((_dirty || !_diskReplayable) && _text == _reviewText
            && Ask("The patches apply only to the text they were made from, which no file holds in a form deck apply accepts" + (_dirty ? " (it is not saved yet)" : $" ({_diskWhy ?? "it differs on disk"})") + ".\n\nSave that text now?",
                "Prose Sound Deck", MessageBoxButton.YesNo, MessageBoxImage.Question) == MessageBoxResult.Yes)
        {
            if (SaveVersion(result: false)) return ReferenceEquals(_review, review);
            // Without its source the patch file is no use: that review counts as unsaved still.
            if (ReferenceEquals(_review, review)) _reviewSaved = false;
            return false;
        }
        // Still the review on screen (one may have arrived during the question).
        return ReferenceEquals(_review, review);
    }

    private void CloseReview_Click(object sender, RoutedEventArgs e)
    {
        if (_busy || !ConfirmDropReview()) return;
        EndReview();
        ClearResult();
        Render();
        SetStatus("Review closed.");
    }

    /// <summary>A paid review that has not been saved: ask before it is lost.</summary>
    private bool ConfirmDropReview()
    {
        if (_review == null || _reviewSaved) return true;
        var review = _review;
        var r = Ask("The review's candidate rewrites (already paid for) are not saved.\n\nSave them as a patch file first?",
            "Prose Sound Deck", MessageBoxButton.YesNoCancel, MessageBoxImage.Warning);
        // The answer is about the review asked about: if another arrived meanwhile, stop here (the
        // action can be tried again, and will ask about the new one).
        if (!ReferenceEquals(_review, review))
        {
            SetStatus(_review == null
                ? "The review closed while you were asked about it (a run finished): try again."
                : "A new review arrived while you were asked about the last one: try again.");
            return false;
        }
        if (r == MessageBoxResult.No) { _reviewDropped = review; return true; }
        return r == MessageBoxResult.Yes && SavePatches();
    }

    private void EndReview()
    {
        _review = null;
        _reviewText = "";
        _reviewGen = -1;
        _reviewSaved = false;
        _previewAgain = false;
        _reviewDropped = null;
        _choiceRev++;
        _reviewIslands = [];
        _reviewTransforms = [];
        ReviewTransformList.ItemsSource = null;
        ReviewIslandList.ItemsSource = null;
        ReviewPanel.Visibility = Visibility.Collapsed;
    }

    // ------------------------------------------------------------------------------------------
    // Settings and helpers
    // ------------------------------------------------------------------------------------------

    private readonly Dictionary<string, ModelCatalogue> _catalogues = [];
    private readonly Dictionary<string, string> _catalogueErrors = [];
    private readonly HashSet<string> _catalogueLoading = [];
    private bool _fillingModels; // the lists are being filled by code, not chosen from
    private string _effort = "low"; // the level asked for, whatever the model on screen takes

    private string? _shownProvider; // whose models the lists hold
    private ModelChoice? _unlisted; // the saved model, when the list lacks it

    private ModelChoice? SelectedModel => ModelBox.SelectedItem as ModelChoice;

    /// <summary>The price last typed for this model (0 in, 1 out).</summary>
    private double? SavedPrice(string id, int i) =>
        _settings.Prices.TryGetValue($"{ProviderName}:{id}", out var p) && p.Length == 2 && TryNum(p[i] ?? "", out var v) ? v : null;

    private bool Listed(ModelChoice m) => _catalogues.GetValueOrDefault(ProviderName)?.Models.Contains(m) == true;

    private void ProviderBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!IsInitialized) return;
        // Loading is noted before the lists are drawn, so price boxes are not offered meanwhile.
        // Direct accounts are asked for every time, since the list belongs to the key, which may
        // have changed; the engine answers from its saved list when it has not.
        if (ProviderName != "openrouter") _catalogues.Remove(ProviderName);
        if (!_catalogues.ContainsKey(ProviderName)) _ = LoadModels(ProviderName, refresh: false);
        ShowModels();
    }

    private void RefreshModels_Click(object sender, RoutedEventArgs e) => _ = LoadModels(ProviderName, refresh: true);

    private async Task LoadModels(string provider, bool refresh)
    {
        if (!_catalogueLoading.Add(provider)) return;
        ShowListInfo();
        ModelCatalogue? got = null;
        string? error = null;
        try { got = await ModelCatalogue.Load(DeckClient.FindEngine(), provider, refresh); }
        catch (Exception ex) { error = ex.Message; }
        // Nothing changes behind an open question (its message loop runs this): the prices it
        // quotes stay on screen until it is answered.
        while (_modal > 0) await Task.Delay(150);
        if (got != null) { _catalogues[provider] = got; _catalogueErrors.Remove(provider); }
        else
        {
            _catalogueErrors[provider] = error ?? "unknown error";
            // The engine falls back on its saved list, so an error here means it has none for this
            // key: one on screen is another key's.
            if (provider != "openrouter") _catalogues.Remove(provider);
        }
        _catalogueLoading.Remove(provider);
        if (ProviderName == provider) ShowModels();
    }

    /// <summary>Fill the company and model lists for the account chosen, on the model last used.</summary>
    private void ShowModels()
    {
        var provider = ProviderName;
        var models = _catalogues.GetValueOrDefault(provider)?.Models ?? [];
        // A company chosen but no model yet: a refresh must not choose one.
        var waiting = provider == "openrouter" && _shownProvider == provider && SelectedModel == null;
        var company = CompanyBox.SelectedItem as string;
        var id = _settings.Models.GetValueOrDefault(provider)?.Trim();
        // OpenRouter ids are "company/model": anything else is a name left half typed by an
        // earlier version, which had no list.
        if (string.IsNullOrEmpty(id) || (provider == "openrouter" && (id.IndexOf('/') <= 0 || id.EndsWith('/'))))
            id = provider switch { "anthropic" => "claude-opus-5-5", "openrouter" => "z-ai/glm-5.4", _ => "" };
        var chosen = models.FirstOrDefault(m => m.Id == id);
        var companies = models.Select(m => m.Company).Distinct().ToList();
        // Prices being typed for a model the list lacks survive a refresh.
        var typed = _shownProvider == provider && SelectedModel?.Id == id && PriceRow.Visibility == Visibility.Visible ? (PriceInBox.Text, PriceOutBox.Text) : default;
        _unlisted = null;
        if (chosen == null && id.Length > 0)
        {
            // Not in the list, or no list yet: keep it (with the prices last typed for it).
            var maker = id.Contains('/') ? id[..(id.IndexOf('/') + 1)] : "";
            var its = maker.Length == 0 ? "" : models.FirstOrDefault(m => m.Id.StartsWith(maker, StringComparison.Ordinal))?.Company ?? maker.TrimEnd('/');
            _unlisted = chosen = new ModelChoice { Id = id, Name = models.Count > 0 ? id + " (not in the list)" : id, Company = its };
            if (!companies.Contains(its)) companies.Add(its);
        }
        else if (chosen != null && provider == "openrouter") _settings.CompanyModels[chosen.Company] = chosen.Id;
        _fillingModels = true;
        CompanyLabel.Visibility = CompanyBox.Visibility = provider == "openrouter" ? Visibility.Visible : Visibility.Collapsed;
        CompanyBox.ItemsSource = companies;
        // The company waiting may have gone from the list; then none is chosen.
        if (!waiting) company = chosen?.Company;
        else if (company != null && !companies.Contains(company)) company = null;
        CompanyBox.SelectedItem = company;
        ModelBox.ItemsSource = models.Where(m => provider != "openrouter" || m.Company == company)
            .Prepend(_unlisted?.Company == company || provider != "openrouter" ? _unlisted : null).OfType<ModelChoice>().ToList();
        ModelBox.SelectedItem = waiting ? null : chosen;
        _fillingModels = false;
        _shownProvider = provider;
        ShowModel();
        if (typed.Item1 != null && PriceRow.Visibility == Visibility.Visible) (PriceInBox.Text, PriceOutBox.Text) = typed;
        ShowListInfo();
    }

    private void CompanyBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_fillingModels || CompanyBox.SelectedItem is not string company) return;
        var models = (_catalogues.GetValueOrDefault(ProviderName)?.Models ?? []).Where(m => m.Company == company).ToList();
        if (_unlisted?.Company == company) models.Insert(0, _unlisted);
        _fillingModels = true;
        ModelBox.ItemsSource = models;
        _fillingModels = false;
        // Back to the model last used from this company; a new company is left for the user to
        // choose, since the newest model is often the dearest.
        ModelBox.SelectedItem = (_settings.CompanyModels.TryGetValue(company, out var last) ? models.FirstOrDefault(m => m.Id == last) : null)
            ?? models.FirstOrDefault(m => ReferenceEquals(m, _unlisted));
        if (ModelBox.SelectedItem == null) ShowModel();
    }

    private void ModelBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_fillingModels || SelectedModel is not { } m) return;
        _settings.Models[ProviderName] = m.Id;
        if (ProviderName == "openrouter") _settings.CompanyModels[m.Company] = m.Id;
        ShowModel();
    }

    /// <summary>Show the chosen model's price, and offer only what it takes.</summary>
    private void ShowModel()
    {
        var m = SelectedModel;
        var listed = m != null && Listed(m);
        ModelInfo.Text = m == null ? "Choose a model." : listed ? m.Details : "";
        var (pin, pout) = listed || m == null ? (m?.PriceIn, m?.PriceOut) : (SavedPrice(m.Id, 0), SavedPrice(m.Id, 1));
        PriceInBox.Text = pin?.ToString("0.######", CultureInfo.InvariantCulture) ?? "";
        PriceOutBox.Text = pout?.ToString("0.######", CultureInfo.InvariantCulture) ?? "";
        // Prices are typed only when the list has none for this model.
        var ask = m != null && !(listed && m.Priced) && !_catalogueLoading.Contains(ProviderName);
        PriceLabel.Visibility = PriceRow.Visibility = ask ? Visibility.Visible : Visibility.Collapsed;

        // Offer the levels this model takes; if the one asked for is not among them, the nearest
        // cheaper one, else the nearest dearer.
        var levels = EffortBox.Items.Cast<ComboBoxItem>().ToList();
        foreach (var it in levels) it.IsEnabled = m?.Efforts == null || m.Efforts.Contains((string)it.Content);
        var at = Math.Max(0, levels.FindIndex(it => (string)it.Content == _effort));
        var pick = levels.Take(at + 1).LastOrDefault(it => it.IsEnabled) ?? levels.Skip(at).FirstOrDefault(it => it.IsEnabled);
        _fillingModels = true;
        EffortBox.SelectedItem = pick;
        _fillingModels = false;
        EffortBox.IsEnabled = pick != null;
        EffortBox.ToolTip = pick == null ? "This model has no effort setting here." : "How long the model thinks first. More costs more. Levels this model does not take are greyed out.";
    }

    private void ShowListInfo()
    {
        var c = _catalogues.GetValueOrDefault(ProviderName);
        var when = c == null ? "" : c.FetchedAt.ToLocalTime() is var t && t.Date == DateTime.Today ? $"today at {t:HH:mm}" : t.ToString("d MMM");
        ListInfo.Text =
            _catalogueLoading.Contains(ProviderName) ? "Getting the model list…"
            : _catalogueErrors.TryGetValue(ProviderName, out var err) ? $"No {(c == null ? "" : "new ")}model list: {err}."
            : c == null ? ""
            : c.Note != null ? $"Prices from {when}: {c.Note}."
            : $"Prices from {when}." + (c.Models.Any(m => m.Score != null) ? " Scores: Artificial Analysis." : "");
    }

    private void EffortBox_SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_fillingModels || !IsInitialized) return;
        if ((EffortBox.SelectedItem as ComboBoxItem)?.Content is string s) _effort = s;
    }

    private void ApplySettings()
    {
        _effort = _settings.Effort;
        var was = ProviderBox.SelectedItem;
        SelectTag(ProviderBox, _settings.Provider);
        // A change of account shows its models; otherwise do it here.
        if (ReferenceEquals(was, ProviderBox.SelectedItem)) ProviderBox_SelectionChanged(this, null!);
        SelectTag(ScopeBox, _settings.Scope);
        MaxCostBox.Text = _settings.MaxCost;
        RepairBox.IsChecked = _settings.Repair;
        foreach (ComboBoxItem it in CandidatesBox.Items) it.IsSelected = (string)it.Content == Math.Clamp(_settings.Candidates, 2, 6).ToString(CultureInfo.InvariantCulture);
        ReviewBox.IsChecked = _settings.Review;
        ReviewBox_Changed(this, null!);
    }

    private static void SelectTag(ComboBox box, string tag)
    {
        foreach (ComboBoxItem it in box.Items) if ((string)it.Tag == tag) { box.SelectedItem = it; return; }
    }

    private void SaveSettings()
    {
        _settings.Provider = ProviderName;
        if (SelectedModel is { } m)
        {
            _settings.Models[ProviderName] = m.Id;
            // Only typed prices are kept: the list has the rest, and newer.
            if (PriceRow.Visibility == Visibility.Visible) _settings.Prices[$"{ProviderName}:{m.Id}"] = [PriceInBox.Text.Trim(), PriceOutBox.Text.Trim()];
        }
        _settings.Effort = _effort;
        _settings.Scope = (ScopeBox.SelectedItem as ComboBoxItem)?.Tag as string ?? "flagged";
        _settings.MaxCost = MaxCostBox.Text.Trim();
        _settings.Repair = RepairBox.IsChecked == true;
        _settings.Review = ReviewMode;
        _settings.Candidates = Candidates;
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
        if (!_previewing) SetChoicesEnabled(false);
        var failed = false;
        try { await work(); }
        catch (Exception ex) { SetStatus("Error: " + ex.Message); failed = true; }
        finally
        {
            _busy = false;
            Busy.Visibility = Visibility.Hidden;
            SetEnabled(true);
            SetChoicesEnabled(true);
        }
        // A choice made while something else ran is previewed now (not after a failure, whose
        // message would be replaced; the next choice or Keep previews it).
        if (failed) { _previewAgain = false; _previewEpoch++; }
        else if (_previewAgain && _review != null) { _previewAgain = false; QueuePreview(); }
    }

    private void SetEnabled(bool on) =>
        TransformBtn.IsEnabled = EstimateBtn.IsEnabled = MixBtn.IsEnabled = OpenBtn.IsEnabled = KeepBtn.IsEnabled = DiscardBtn.IsEnabled =
            SavePatchesBtn.IsEnabled = CloseReviewBtn.IsEnabled = on;
    // The review's choices stay live during a free preview: a click then queues another.
    private void SetChoicesEnabled(bool on) => ReviewTransformList.IsEnabled = ReviewIslandList.IsEnabled = on;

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
        "punct.semicolon_to_stop" => "Semicolon → full stop",
        "lex.intensifiers" => "Cut very/really/rather",
        _ => id,
    };
}

/// <summary>One choice for a reviewed passage: a candidate rewrite, or the original (no Id).</summary>
public sealed class ReviewChoice : INotifyPropertyChanged
{
    public string? Id { get; init; }
    public required string Group { get; init; }
    public required string Label { get; init; }
    public string Detail { get; init; } = "";
    public Visibility HasDetail => Detail.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
    public string? Tip { get; init; }
    public string? Replacement { get; init; }
    public bool Refused { get; init; }
    public Action? Changed { get; init; }
    private bool _on;
    public bool On
    {
        get => _on;
        set
        {
            if (_on == value) return;
            _on = value;
            PropertyChanged?.Invoke(this, new(nameof(On)));
            Changed?.Invoke();
        }
    }
    /// <summary>Set without asking for a preview (while the list is built).</summary>
    public void SetQuietly(bool on) { _on = on; PropertyChanged?.Invoke(this, new(nameof(On))); }
    public event PropertyChangedEventHandler? PropertyChanged;
}

public sealed class ReviewIsland : INotifyPropertyChanged
{
    private string _status = "";
    /// <summary>Why the chosen rewrite did not go in (empty when it did).</summary>
    public string Status
    {
        get => _status;
        set { if (_status == value) return; _status = value; PropertyChanged?.Invoke(this, new(nameof(Status))); PropertyChanged?.Invoke(this, new(nameof(HasStatus))); }
    }
    public Visibility HasStatus => _status.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
    public event PropertyChangedEventHandler? PropertyChanged;
    public required int Number { get; init; }
    public required string Title { get; init; }
    public required string Note { get; init; }
    public required Brush Fill { get; init; }
    public required List<ReviewChoice> Choices { get; init; }
    public string? Expected { get; init; }
    public Visibility CanShow => Expected != null ? Visibility.Visible : Visibility.Collapsed;
}

public sealed class ReviewTransform : INotifyPropertyChanged
{
    public required string Rule { get; init; }
    public required string Label { get; init; }
    public string? Tip { get; init; }
    public Action? Changed { get; init; }
    private bool _on;
    public bool On
    {
        get => _on;
        set
        {
            if (_on == value) return;
            _on = value;
            PropertyChanged?.Invoke(this, new(nameof(On)));
            Changed?.Invoke();
        }
    }
    public event PropertyChangedEventHandler? PropertyChanged;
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
