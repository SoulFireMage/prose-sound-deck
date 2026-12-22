using System.IO;
using System.Text.Json;

namespace ProseDeck;

public static class Diff
{
    /// <summary>
    /// Which paragraphs of `after` are new or changed, by aligning the two lists on identical
    /// paragraphs (longest common subsequence). For each changed paragraph, the original it most
    /// likely replaced, when there is one.
    /// </summary>
    public static (HashSet<int> Changed, Dictionary<int, string> Original) ChangedParagraphs(List<string> before, List<string> after)
    {
        // Exact comparison: a whitespace-only edit is still a change the user should see.
        var a = before.ToArray();
        var b = after.ToArray();
        var changed = new HashSet<int>();
        var original = new Dictionary<int, string>();
        // Matching paragraphs at both ends need no table; only the middle does.
        int pre = 0;
        while (pre < a.Length && pre < b.Length && a[pre] == b[pre]) pre++;
        int suf = 0;
        while (suf < a.Length - pre && suf < b.Length - pre && a[^(suf + 1)] == b[^(suf + 1)]) suf++;
        a = a[pre..(a.Length - suf)];
        b = b[pre..(b.Length - suf)];
        int n = a.Length, m = b.Length;
        if ((long)n * m > 4_000_000)
        {
            // Too large to align: pair the middle paragraphs in order.
            for (int j = 0; j < m; j++)
            {
                if (j < n && a[j] == b[j]) continue;
                changed.Add(pre + j);
                if (j < n) original[pre + j] = a[j];
            }
            return (changed, original);
        }
        var dp = new int[n + 1, m + 1];
        for (int i = n - 1; i >= 0; i--)
            for (int j = m - 1; j >= 0; j--)
                dp[i, j] = a[i] == b[j] ? dp[i + 1, j + 1] + 1 : Math.Max(dp[i + 1, j], dp[i, j + 1]);
        int x = 0, y = 0;
        var pendingBefore = new List<int>();
        void Flush(List<int> pendingAfter)
        {
            // Pair the unmatched runs in order: the k-th new paragraph replaced the k-th old one.
            for (int k = 0; k < pendingAfter.Count; k++)
                if (k < pendingBefore.Count) original[pre + pendingAfter[k]] = a[pendingBefore[k]];
            pendingBefore.Clear();
        }
        var pendingAfter = new List<int>();
        while (x < n || y < m)
        {
            if (x < n && y < m && a[x] == b[y])
            {
                Flush(pendingAfter);
                pendingAfter.Clear();
                x++; y++;
            }
            else if (y < m && (x >= n || dp[x, y + 1] >= dp[x + 1, y]))
            {
                changed.Add(pre + y);
                pendingAfter.Add(y);
                y++;
            }
            else
            {
                pendingBefore.Add(x);
                x++;
            }
        }
        Flush(pendingAfter);
        return (changed, original);
    }
}

/// <summary>Front-end preferences in ~/.prosedeck/gui.json (never keys).</summary>
public sealed class Settings
{
    public string Provider { get; set; } = "anthropic";
    public Dictionary<string, string> Models { get; set; } = [];
    /// <summary>By "account:model id": the prices in and out typed for a model the list lacks. An earlier
    /// version saved prices by account alone; those are not used, since they name no model.</summary>
    public Dictionary<string, string[]> Prices { get; set; } = [];
    /// <summary>The model last chosen from each company, to come back to.</summary>
    public Dictionary<string, string> CompanyModels { get; set; } = [];
    public string Effort { get; set; } = "low";
    public string Scope { get; set; } = "flagged";
    public string MaxCost { get; set; } = "0.50";
    public bool Repair { get; set; }
    public bool Review { get; set; }
    public int Candidates { get; set; } = 4;
    public bool ConfirmCost { get; set; } = true;
    public Dictionary<string, bool> Rules { get; set; } = [];
    public string? LastFolder { get; set; }
    public string? LastSignal { get; set; }
    /// <summary>A POS model for the engine (deck --pos-model), e.g. the non-commercial
    /// pos-fiction.bin, as a full path (a relative one is taken from the folder the app was
    /// started in); unset, the engine uses its default, assets/pos.bin.</summary>
    public string? PosModel { get; set; }

    /// <summary>The app's and the engine's folder (settings, keys, profiles, cache):
    /// PROSEDECK_HOME, else ~/.prosedeck.</summary>
    public static string Home
    {
        get
        {
            var home = Environment.GetEnvironmentVariable("PROSEDECK_HOME");
            return string.IsNullOrEmpty(home) ? DefaultHome : home;
        }
    }

    public static string DefaultHome => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".prosedeck");

    private static string FilePath => Path.Combine(Home, "gui.json");

    public static Settings Load()
    {
        try
        {
            if (File.Exists(FilePath) && JsonSerializer.Deserialize<Settings>(File.ReadAllText(FilePath)) is { } s)
                return s.Sanitised();
        }
        catch { }
        return new();
    }

    /// <summary>A hand-edited or damaged file must not stop the app starting: fill any gaps.</summary>
    private Settings Sanitised()
    {
        var d = new Settings();
        Provider ??= d.Provider;
        Models = (Models ?? []).Where(kv => kv.Value != null).ToDictionary();
        CompanyModels = (CompanyModels ?? []).Where(kv => kv.Value != null).ToDictionary();
        Prices = (Prices ?? []).Where(kv => kv.Value is { Length: >= 2 }).ToDictionary();
        Effort ??= d.Effort;
        Scope ??= d.Scope;
        MaxCost ??= d.MaxCost;
        Rules ??= [];
        return this;
    }

    public void Save()
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(FilePath)!);
            File.WriteAllText(FilePath, JsonSerializer.Serialize(this, new JsonSerializerOptions { WriteIndented = true }));
        }
        catch { }
    }
}

/// <summary>Whether two paths name one file or folder: the same volume and file index when both
/// exist (so a hard link, a symbolic link or a path through a junction counts), else the same full
/// path.</summary>
public static class FileIdentity
{
    // BY_HANDLE_FILE_INFORMATION: FILETIMEs are pairs of 32-bit fields (no 8-byte alignment).
    [System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
    private struct ByHandleFileInformation
    {
        public uint FileAttributes;
        public uint CreationLow, CreationHigh, AccessLow, AccessHigh, WriteLow, WriteHigh;
        public uint VolumeSerialNumber, FileSizeHigh, FileSizeLow, NumberOfLinks, FileIndexHigh, FileIndexLow;
    }

    [System.Runtime.InteropServices.DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetFileInformationByHandle(Microsoft.Win32.SafeHandles.SafeFileHandle file, out ByHandleFileInformation info);

    [System.Runtime.InteropServices.DllImport("kernel32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    private static extern Microsoft.Win32.SafeHandles.SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);

    private const uint ShareAll = 7, OpenExisting = 3, BackupSemantics = 0x02000000;

    /// <summary>(volume, index) of an existing file or folder, following links; null otherwise.</summary>
    public static (uint, uint, uint)? Id(string path)
    {
        if (!File.Exists(path) && !Directory.Exists(path)) return null;
        // Access 0 reads attributes only; backup semantics opens folders too.
        using var h = CreateFileW(path, 0, ShareAll, IntPtr.Zero, OpenExisting, BackupSemantics, IntPtr.Zero);
        if (h.IsInvalid) return null;
        return GetFileInformationByHandle(h, out var i) ? (i.VolumeSerialNumber, i.FileIndexHigh, i.FileIndexLow) : null;
    }

    public static bool Same(string a, string b)
    {
        if (string.Equals(Path.GetFullPath(a), Path.GetFullPath(b), StringComparison.OrdinalIgnoreCase)) return true;
        var (ia, ib) = (Id(a), Id(b));
        return ia != null && ia == ib;
    }

    [System.Runtime.InteropServices.DllImport("kernel32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    private static extern uint GetFinalPathNameByHandleW(Microsoft.Win32.SafeHandles.SafeFileHandle file, System.Text.StringBuilder path, uint size, uint flags);

    /// <summary>The real location of an existing file or folder, every link and junction on the
    /// way resolved; null if it cannot be opened.</summary>
    public static string? FinalPath(string path)
    {
        using var h = CreateFileW(path, 0, ShareAll, IntPtr.Zero, OpenExisting, BackupSemantics, IntPtr.Zero);
        if (h.IsInvalid) return null;
        var sb = new System.Text.StringBuilder(1024);
        var n = GetFinalPathNameByHandleW(h, sb, (uint)sb.Capacity, 0);
        if (n == 0 || n >= sb.Capacity) return null;
        var p = sb.ToString();
        if (p.StartsWith(@"\\?\UNC\", StringComparison.Ordinal)) p = @"\\" + p[8..];
        else if (p.StartsWith(@"\\?\", StringComparison.Ordinal)) p = p[4..];
        return p;
    }

    /// <summary>Where a path (existing or new) really is: its nearest existing folder resolved,
    /// with the rest of the path after it.</summary>
    private static string Resolved(string path)
    {
        var full = Path.GetFullPath(path);
        var rest = "";
        for (var d = full; !string.IsNullOrEmpty(d); d = Path.GetDirectoryName(d))
        {
            if ((Directory.Exists(d) || File.Exists(d)) && FinalPath(d) is { } real)
                return rest.Length == 0 ? real : Path.Combine(real, rest);
            rest = rest.Length == 0 ? Path.GetFileName(d) : Path.Combine(Path.GetFileName(d), rest);
        }
        return full;
    }

    /// <summary>Whether a path (existing or new) lies inside a folder, at any depth, judged on real
    /// locations, so links and junctions (to the folder or to anything inside it) count.</summary>
    public static bool Inside(string path, string folder)
    {
        static bool Under(string p, string f)
        {
            f = f.TrimEnd(Path.DirectorySeparatorChar) + Path.DirectorySeparatorChar;
            return p.StartsWith(f, StringComparison.OrdinalIgnoreCase) || string.Equals(p + Path.DirectorySeparatorChar, f, StringComparison.OrdinalIgnoreCase);
        }
        if (Under(Path.GetFullPath(path), Path.GetFullPath(folder))) return true;
        return Under(Resolved(path), Resolved(folder));
    }
}
