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
    public Dictionary<string, string[]> Prices { get; set; } = [];
    public string Effort { get; set; } = "low";
    public string Scope { get; set; } = "flagged";
    public string MaxCost { get; set; } = "0.50";
    public bool Repair { get; set; }
    public bool ConfirmCost { get; set; } = true;
    public Dictionary<string, bool> Rules { get; set; } = [];
    public string? LastFolder { get; set; }
    public string? LastSignal { get; set; }
    /// <summary>A POS model for the engine (deck --pos-model), e.g. the non-commercial
    /// pos-fiction.bin, as a full path (a relative one is taken from the folder the app was
    /// started in); unset, the engine uses its default, assets/pos.bin.</summary>
    public string? PosModel { get; set; }

    private static string FilePath
    {
        get
        {
            var home = Environment.GetEnvironmentVariable("PROSEDECK_HOME");
            if (string.IsNullOrEmpty(home)) home = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".prosedeck");
            return Path.Combine(home, "gui.json");
        }
    }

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
