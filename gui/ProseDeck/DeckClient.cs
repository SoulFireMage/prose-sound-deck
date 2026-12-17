using System.Collections.Concurrent;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace ProseDeck;

/// <summary>
/// Talks to the Rust engine through `deck --stdio`: one JSON request per line, one JSON reply per
/// line, matched by id. The engine process starts once and keeps its dictionary loaded.
/// </summary>
public sealed class DeckClient : IDisposable
{
    private readonly Process _proc;
    private readonly ConcurrentDictionary<long, TaskCompletionSource<JsonNode?>> _pending = new();
    private readonly SemaphoreSlim _writeLock = new(1, 1);
    private long _nextId;
    private volatile DeckException? _closed; // set once the engine's output ends
    private string? _fault;
    private readonly StringBuilder _stderr = new();

    public string EnginePath { get; }

    /// <summary>True once the engine has stopped or been stopped; start a new client then.</summary>
    public bool IsClosed => _closed != null;

    private DeckClient(string path, string? posModel)
    {
        EnginePath = path;
        var psi = new ProcessStartInfo(path)
        {
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true,
            StandardInputEncoding = new UTF8Encoding(false),
            StandardOutputEncoding = new UTF8Encoding(false),
            StandardErrorEncoding = new UTF8Encoding(false),
            WorkingDirectory = Path.GetDirectoryName(path)!,
        };
        // The engine runs in its own folder, so a relative model path is made absolute here,
        // against the folder the app was started from.
        if (!string.IsNullOrWhiteSpace(posModel)) psi.ArgumentList.Add("--pos-model=" + Path.GetFullPath(posModel.Trim()));
        psi.ArgumentList.Add("--stdio");
        _proc = Process.Start(psi) ?? throw new InvalidOperationException("could not start the deck engine");
        _proc.ErrorDataReceived += (_, e) =>
        {
            if (e.Data == null) return;
            lock (_stderr)
            {
                _stderr.AppendLine(e.Data);
                if (_stderr.Length > 8000) _stderr.Remove(0, _stderr.Length - 8000); // keep the tail
            }
        };
        _proc.BeginErrorReadLine();
        _ = Task.Run(ReadLoop);
    }

    /// <summary>
    /// Find deck.exe: PROSEDECK_ENGINE (which must exist if set), beside the app, or the build
    /// output of the Prose Sound Deck checkout this app was built in. Never another project's
    /// deck.exe: the engine receives manuscripts and inherits API keys from the environment.
    /// </summary>
    public static string FindEngine()
    {
        var env = Environment.GetEnvironmentVariable("PROSEDECK_ENGINE");
        if (!string.IsNullOrEmpty(env))
            return File.Exists(env) ? Path.GetFullPath(env) : throw new DeckException($"PROSEDECK_ENGINE is set to '{env}', which does not exist.");
        var here = AppContext.BaseDirectory;
        var beside = Path.Combine(here, "deck.exe");
        if (File.Exists(beside)) return beside;
        for (var dir = new DirectoryInfo(here); dir != null; dir = dir.Parent)
        {
            // Only a checkout of this project: its workspace has the deck-cli crate and this app.
            if (!File.Exists(Path.Combine(dir.FullName, "crates", "deck-cli", "Cargo.toml"))) continue;
            if (!File.Exists(Path.Combine(dir.FullName, "gui", "ProseDeck", "ProseDeck.csproj"))) continue;
            foreach (var sub in new[] { "release", "debug" })
            {
                var p = Path.Combine(dir.FullName, "target", sub, "deck.exe");
                if (File.Exists(p)) return p;
            }
            break;
        }
        throw new DeckException("deck.exe not found. Build it with 'cargo build --release', or set PROSEDECK_ENGINE to its path.");
    }

    public static DeckClient Start(string path, string? posModel = null) => new(path, posModel);

    private async Task ReadLoop()
    {
        try
        {
            while (true)
            {
                var line = await _proc.StandardOutput.ReadLineAsync();
                if (line == null) break;
                if (string.IsNullOrWhiteSpace(line)) continue;
                // Validate the whole reply before touching the request it answers. Anything the
                // client cannot match to a request is a protocol failure: stop, failing everything.
                JsonObject obj;
                try { obj = JsonNode.Parse(line)?.AsObject() ?? throw new FormatException("empty reply"); }
                catch (Exception ex) { _fault = "the engine sent a reply that is not JSON (" + ex.Message + ")"; break; }
                long id;
                if (obj["id"] is JsonValue idv && idv.TryGetValue<long>(out var parsedId)) id = parsedId;
                else
                {
                    _fault = "the engine could not read a request: " + (obj["error"] is JsonValue ev && ev.TryGetValue<string>(out var es) ? es : "unknown error");
                    break;
                }
                if (obj["ok"] is not JsonValue okv || !okv.TryGetValue<bool>(out var ok))
                {
                    _fault = "the engine sent a malformed reply";
                    break;
                }
                if (ok && !obj.ContainsKey("result"))
                {
                    _fault = "the engine sent a reply with no result";
                    break;
                }
                var error = obj["error"] is JsonValue erv && erv.TryGetValue<string>(out var em) ? em : "unknown engine error";
                if (_pending.TryRemove(id, out var tcs))
                {
                    if (ok) tcs.TrySetResult(obj["result"]?.DeepClone());
                    else tcs.TrySetException(new DeckException(error));
                }
            }
        }
        catch (Exception ex)
        {
            _fault ??= "lost contact with the engine (" + ex.Message + ")";
        }
        finally
        {
            // Let stderr finish arriving, so a crash explains itself.
            try { if (_proc.WaitForExit(2000)) _proc.WaitForExit(); } catch { }
            string err;
            lock (_stderr) err = _stderr.ToString().Trim();
            var ex = new DeckException((_fault ?? "the deck engine stopped") + (err.Length > 0 ? ": " + err : ""));
            _closed = ex;
            foreach (var id in _pending.Keys)
                if (_pending.TryRemove(id, out var p)) p.TrySetException(ex);
        }
    }

    /// <summary>Send one request. `fields` are added to {"id", "op"}. Fails after `timeout`
    /// (default two minutes; a model call needs longer).</summary>
    public async Task<JsonNode?> Request(string op, JsonObject? fields = null, TimeSpan? timeout = null)
    {
        if (_closed is { } dead) throw dead;
        var id = Interlocked.Increment(ref _nextId);
        var req = fields?.DeepClone().AsObject() ?? new JsonObject();
        req["id"] = id;
        req["op"] = op;
        var tcs = new TaskCompletionSource<JsonNode?>(TaskCreationOptions.RunContinuationsAsynchronously);
        _pending[id] = tcs;
        // The reader may have stopped before this request was registered: fail it now rather
        // than wait for a reply that cannot come.
        if (_closed is { } closed && _pending.TryRemove(id, out _)) throw closed;
        // One deadline covers queueing, writing and the reply. On a timeout the engine is
        // stopped, so a model call cannot go on spending after the app has given up on it.
        using var cts = new CancellationTokenSource(timeout ?? TimeSpan.FromMinutes(2));
        try
        {
            await _writeLock.WaitAsync(cts.Token);
            try
            {
                if (_proc.HasExited) throw new DeckException("the deck engine is not running");
                await _proc.StandardInput.WriteLineAsync(req.ToJsonString().AsMemory(), cts.Token);
                await _proc.StandardInput.FlushAsync(cts.Token);
            }
            finally { _writeLock.Release(); }
            return await tcs.Task.WaitAsync(cts.Token);
        }
        catch (OperationCanceledException) when (cts.IsCancellationRequested)
        {
            _pending.TryRemove(id, out _);
            Stop();
            throw new DeckException($"the engine did not answer '{op}' in time, so it was stopped (it restarts on the next action)");
        }
        catch (Exception ex) when (ex is not DeckException)
        {
            _pending.TryRemove(id, out _);
            throw new DeckException("could not reach the deck engine: " + ex.Message);
        }
        catch
        {
            _pending.TryRemove(id, out _);
            throw;
        }
    }

    /// <summary>Kill the engine; every waiting request fails and the client is closed.</summary>
    private void Stop()
    {
        try { if (!_proc.HasExited) _proc.Kill(entireProcessTree: true); } catch { }
    }

    public void Dispose()
    {
        try { _proc.StandardInput.Close(); } catch { }
        try { if (!_proc.WaitForExit(1500)) _proc.Kill(); } catch { }
        _proc.Dispose();
    }
}

public sealed class DeckException(string message) : Exception(message);
