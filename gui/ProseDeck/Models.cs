using System.Text;
using System.Text.Json.Nodes;

namespace ProseDeck;

/// <summary>Maps the engine's UTF-8 byte offsets to .NET string (UTF-16) indices.</summary>
public sealed class OffsetMap
{
    private readonly int[] _byteToChar;

    public OffsetMap(string text)
    {
        var bytes = Encoding.UTF8.GetByteCount(text);
        _byteToChar = new int[bytes + 1];
        int b = 0;
        for (int i = 0; i < text.Length; i++)
        {
            int len;
            if (char.IsHighSurrogate(text[i]) && i + 1 < text.Length && char.IsLowSurrogate(text[i + 1]))
            {
                len = 4;
                for (int k = 0; k < len; k++) _byteToChar[b + k] = i;
                b += len;
                i++;
                continue;
            }
            len = Encoding.UTF8.GetByteCount(text.AsSpan(i, 1));
            for (int k = 0; k < len; k++) _byteToChar[b + k] = i;
            b += len;
        }
        _byteToChar[bytes] = text.Length;
    }

    public int ToChar(long byteOffset) => _byteToChar[Math.Clamp((int)byteOffset, 0, _byteToChar.Length - 1)];
}

/// <summary>One measurement window: character range, raw and smoothed value, and its scene.</summary>
public sealed record Sample(int Start, int End, double? Value, double? Smoothed, int Index, long Scene);

public sealed class SignalStream
{
    public required string Name { get; init; }
    public required List<Sample> Samples { get; init; }
    public double? Median { get; init; }
    public double? P10 { get; init; }
    public double? P90 { get; init; }
}

public sealed class SignalInfo
{
    public required string Id { get; init; }
    public required string Family { get; init; }
    public required string Unit { get; init; }
    public required string Direction { get; init; }
    public required string Description { get; init; }
    public required string Grain { get; init; }
    public required string Status { get; init; }
    public required Dictionary<string, SignalStream> Streams { get; init; }

    private static readonly Dictionary<string, string> Names = new()
    {
        ["sound.stop_frac"] = "Stops (p, b, t, d, k, g)",
        ["sound.fric_frac"] = "Fricatives (f, v, s, z, th…)",
        ["sound.sonorant_frac"] = "Sonorants (m, n, l, r…)",
        ["sound.sibilant_frac"] = "Sibilants (s, z, sh…)",
        ["sound.hardness"] = "Hardness",
        ["sound.assonance"] = "Assonance",
        ["sound.assonance_same_word"] = "Assonance within words",
        ["sound.alliteration"] = "Alliteration (stressed)",
        ["sound.alliteration_initial"] = "Alliteration (first letters)",
        ["sound.consonance"] = "Consonance",
        ["word.syllables_mean"] = "Syllables per word",
        ["word.mono_frac"] = "One-syllable words",
        ["sentence.length"] = "Sentence length",
        ["sentence.contrast"] = "Sentence-length contrast",
        ["pause.density"] = "Pauses per sentence",
        ["pause.comma"] = "Commas",
        ["pause.semicolon"] = "Semicolons",
        ["pause.colon"] = "Colons",
        ["pause.dash"] = "Dashes",
        ["pause.ellipsis"] = "Ellipses",
        ["pause.paren"] = "Brackets",
        ["pause.span_mean"] = "Words between pauses",
        ["echo.near"] = "Nearby repetition",
        ["echo.far"] = "Distant repetition",
        ["echo.exact_near"] = "Nearby exact repeats",
        ["echo.anaphora"] = "Repeated sentence openings",
        ["echo.epistrophe"] = "Repeated sentence endings",
        ["syntax.pos_parallel"] = "Parallel sentence shape",
        ["orn.adj_density"] = "Adjectives",
        ["orn.adv_density"] = "Adverbs",
        ["orn.manner_adv_density"] = "Manner adverbs (-ly)",
        ["stress.npvi"] = "Uneven stress gaps (experimental)",
        ["stress.ac2"] = "Two-beat rhythm (experimental)",
        ["stress.ac3"] = "Three-beat rhythm (experimental)",
        ["syntax.depth"] = "Sentence nesting depth (experimental)",
        ["syntax.depth_resid"] = "Nesting beyond length (experimental)",
        ["syntax.subord_frac"] = "Subordinate clauses (experimental)",
        ["syntax.root_pos"] = "Main-verb position (experimental)",
        ["lex.concreteness"] = "Concreteness",
        ["page.dialogue_frac"] = "Dialogue share",
        ["page.para_words"] = "Paragraph length",
        ["page.dialogue_paras_per_1k"] = "Dialogue paragraphs per 1k words",
    };

    /// <summary>A readable name: "echo.near" → "Nearby repetition".</summary>
    public string Label
    {
        get
        {
            if (Names.TryGetValue(Id, out var n)) return n;
            var parts = Id.Split('.', 2);
            var head = char.ToUpper(parts[0][0]) + parts[0][1..];
            return parts.Length == 2 ? $"{head} · {parts[1].Replace('_', ' ')}" : head;
        }
    }

    public string FamilyLabel
    {
        get
        {
            // "11 echo" → "Echo"
            var f = Family;
            var sp = f.IndexOf(' ');
            if (sp > 0 && char.IsDigit(f[0])) f = f[(sp + 1)..];
            return f.Length == 0 ? f : char.ToUpper(f[0]) + f[1..];
        }
    }
}

public static class Analysis
{
    /// <summary>A finite number, or null for null, missing or non-numeric values.</summary>
    public static double? Num(JsonNode? n) =>
        n is JsonValue v && v.TryGetValue<double>(out var d) && double.IsFinite(d) ? d : null;

    public static List<SignalInfo> Parse(JsonNode report, OffsetMap map)
    {
        var list = new List<SignalInfo>();
        var signals = report["signals"]?.AsObject();
        if (signals == null) return list;
        foreach (var (id, node) in signals)
        {
            if (node == null) continue;
            var meta = node["meta"]!;
            var streams = new Dictionary<string, SignalStream>();
            foreach (var (sname, snode) in node["streams"]!.AsObject())
            {
                if (snode == null) continue;
                var samples = new List<Sample>();
                var raw = snode["samples"]?.AsArray() ?? [];
                var smooth = snode["smoothed"]?.AsArray();
                for (int i = 0; i < raw.Count; i++)
                {
                    var s = raw[i]!;
                    var span = s["span"]!.AsArray();
                    double? v = Num(s["value"]);
                    double? sm = smooth != null && i < smooth.Count ? Num(smooth[i]) : null;
                    var scene = s["scene"] is JsonValue sv && sv.TryGetValue<long>(out var sc) ? sc : 0;
                    samples.Add(new Sample(map.ToChar(span[0]!.GetValue<long>()), map.ToChar(span[1]!.GetValue<long>()), v, sm, i, scene));
                }
                var sum = snode["summary"];
                streams[sname] = new SignalStream
                {
                    Name = sname,
                    Samples = samples,
                    Median = Num(sum?["median"]),
                    P10 = Num(sum?["p10"]),
                    P90 = Num(sum?["p90"]),
                };
            }
            list.Add(new SignalInfo
            {
                Id = id,
                Family = meta["family"]?.GetValue<string>() ?? "",
                Unit = meta["unit"]?.GetValue<string>() ?? "",
                Direction = meta["direction"]?.GetValue<string>() ?? "",
                Description = meta["description"]?.GetValue<string>() ?? "",
                Grain = meta["grain"]?.GetValue<string>() ?? "",
                Status = meta["status"]?.GetValue<string>() ?? "",
                Streams = streams,
            });
        }
        // Families in catalogue order (the leading number), then id.
        int FamNo(SignalInfo s) => int.TryParse(s.Family.Split(' ')[0], out var n) ? n : 99;
        list.Sort((a, b) => FamNo(a) != FamNo(b) ? FamNo(a).CompareTo(FamNo(b)) : string.CompareOrdinal(a.Id, b.Id));
        return list;
    }
}
