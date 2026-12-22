using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Text;
using System.Text.Json.Nodes;

namespace ProseDeck;

/// <summary>One model in the pick list.</summary>
public sealed class ModelChoice
{
    /// <summary>The id sent to the provider.</summary>
    public required string Id { get; init; }
    public required string Company { get; init; }
    public required string Name { get; init; }
    /// <summary>Dollars per million tokens, in and out.</summary>
    public double? PriceIn { get; init; }
    public double? PriceOut { get; init; }
    public bool VariesByTime { get; init; }
    public long? Context { get; init; }
    /// <summary>Effort levels it takes: null when not known, empty when it has no such setting.</summary>
    public IReadOnlyList<string>? Efforts { get; init; }
    public string? Retires { get; init; }
    public double? Score { get; init; }

    public bool Priced => PriceIn != null && PriceOut != null;

    public string Price => Priced ? $"{Money(PriceIn!.Value)} / {Money(PriceOut!.Value)}" : "price not listed";
    public string ScoreText => Score is { } s ? "AI " + s.ToString("0", CultureInfo.InvariantCulture) : "";

    /// <summary>The line under the pick list.</summary>
    public string Details
    {
        get
        {
            var bits = new List<string>();
            if (Priced) bits.Add($"{Money(PriceIn!.Value)} in, {Money(PriceOut!.Value)} out per million tokens" + (VariesByTime ? " at its dearest (the price varies by time of day)" : ""));
            else bits.Add("No price is listed for this model: enter it below");
            if (Context is { } c) bits.Add(Tokens(c) + " context");
            if (Score != null) bits.Add("AI score " + ScoreText[3..]);
            if (Retires != null) bits.Add("withdrawn on " + Retires);
            return string.Join(" · ", bits);
        }
    }

    /// <summary>At least cents, and every place the price has.</summary>
    public static string Money(double v) => "$" + v.ToString("0.00####", CultureInfo.InvariantCulture);

    private static string Tokens(long n) => n >= 1_000_000
        ? (n / 1e6).ToString("0.#", CultureInfo.InvariantCulture) + "M"
        : (n / 1000.0).ToString("0", CultureInfo.InvariantCulture) + "k";

    /// <summary>For type-to-find and screen readers.</summary>
    public override string ToString() => Name;
}

/// <summary>A provider's models, from `deck models`. The engine fetches them, keeps them for a day
/// and holds the keys; this runs beside the main engine, so the app never waits for the network.</summary>
public sealed class ModelCatalogue
{
    public required DateTimeOffset FetchedAt { get; init; }
    public string? Note { get; init; }
    public required IReadOnlyList<ModelChoice> Models { get; init; }

    public static async Task<ModelCatalogue> Load(string engine, string provider, bool refresh)
    {
        var psi = new ProcessStartInfo(engine)
        {
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true,
            StandardOutputEncoding = new UTF8Encoding(false),
            StandardErrorEncoding = new UTF8Encoding(false),
            WorkingDirectory = Path.GetDirectoryName(engine)!,
        };
        foreach (var a in new[] { "models", "--provider", provider, "--json" }) psi.ArgumentList.Add(a);
        if (refresh) psi.ArgumentList.Add("--refresh");
        using var proc = Process.Start(psi) ?? throw new DeckException("could not start the deck engine");
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(90));
        string stdout, stderr;
        try
        {
            var o = proc.StandardOutput.ReadToEndAsync(cts.Token);
            var e = proc.StandardError.ReadToEndAsync(cts.Token);
            stdout = await o;
            stderr = await e;
            await proc.WaitForExitAsync(cts.Token);
        }
        catch (OperationCanceledException)
        {
            try { proc.Kill(entireProcessTree: true); } catch { }
            throw new DeckException("the model list took too long to arrive");
        }
        if (proc.ExitCode != 0)
        {
            var why = stderr.Split('\n').Select(l => l.Trim()).FirstOrDefault(l => l.Length > 0) ?? "unknown error";
            const string prefix = "deck: error: ";
            throw new DeckException(why.StartsWith(prefix, StringComparison.Ordinal) ? why[prefix.Length..] : why);
        }
        var root = JsonNode.Parse(stdout)?.AsObject() ?? throw new DeckException("the model list was empty");
        return new ModelCatalogue
        {
            FetchedAt = DateTimeOffset.FromUnixTimeSeconds(root["fetched_at"]!.GetValue<long>()),
            Note = root["note"]?.GetValue<string>(),
            Models = root["models"]!.AsArray().Select(m => new ModelChoice
            {
                Id = m!["id"]!.GetValue<string>(),
                Company = m["company"]!.GetValue<string>(),
                Name = m["name"]!.GetValue<string>(),
                PriceIn = m["price_in"]?.GetValue<double>(),
                PriceOut = m["price_out"]?.GetValue<double>(),
                VariesByTime = m["varies_by_time"]?.GetValue<bool>() ?? false,
                Context = m["context"]?.GetValue<long>(),
                Efforts = m["efforts"]?.AsArray().Select(e => e!.GetValue<string>()).ToList(),
                Retires = m["retires"]?.GetValue<string>(),
                Score = m["score"]?.GetValue<double>(),
            }).ToList(),
        };
    }
}
