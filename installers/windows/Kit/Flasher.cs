using System.Diagnostics;
using System.Text;

namespace Anathema.Kit;

/// <summary>How a helper run ended.</summary>
public sealed class FlashResult
{
    public int ExitCode { get; init; }
    public bool SawDone { get; init; }
    public bool Cancelled { get; init; }
    /// <summary>The person said no to the administrator prompt (Win32 error 1223).</summary>
    public bool Declined { get; init; }
    public FlashEvent? LastError { get; init; }
    /// <summary>Plain words when the helper could not be started at all.</summary>
    public string? StartError { get; init; }
    public string StderrTail { get; init; } = "";

    public bool Success => !Cancelled && !Declined && StartError is null && LastError is null && ExitCode == 0;
}

/// <summary>Runs <c>anathema-flash</c> as a child process and streams its events.</summary>
public static class Flasher
{
    public static async Task<FlashResult> RunAsync(
        string helper,
        IReadOnlyList<string> args,
        IDictionary<string, string?>? env,
        Action<FlashEvent> onEvent,
        CancellationToken ct)
    {
        var psi = new ProcessStartInfo
        {
            FileName = helper,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            CreateNoWindow = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
        };
        foreach (var a in args)
        {
            psi.ArgumentList.Add(a);
        }
        if (env is not null)
        {
            foreach (var kv in env)
            {
                if (kv.Value is null)
                {
                    psi.Environment.Remove(kv.Key);
                }
                else
                {
                    psi.Environment[kv.Key] = kv.Value;
                }
            }
        }

        using var proc = new Process { StartInfo = psi };
        try
        {
            proc.Start();
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception || e is InvalidOperationException || e is IOException)
        {
            return new FlashResult { ExitCode = -1, StartError = "A part of this app is missing. Download the installer again." };
        }

        var cancelled = false;
        using var reg = ct.Register(() =>
        {
            try
            {
                cancelled = true;
                proc.Kill(entireProcessTree: true);
            }
            catch (Exception)
            {
                // already gone
            }
        });

        FlashEvent? lastError = null;
        var sawDone = false;
        var tail = new Queue<string>();

        var outTask = Task.Run(async () =>
        {
            string? line;
            while ((line = await proc.StandardOutput.ReadLineAsync().ConfigureAwait(false)) is not null)
            {
                var ev = FlashEvent.Parse(line);
                if (ev is null)
                {
                    continue;
                }
                if (ev.Kind == "error")
                {
                    lastError = ev;
                }
                else if (ev.Kind == "done")
                {
                    sawDone = true;
                }
                onEvent(ev);
            }
        });
        var errTask = Task.Run(async () =>
        {
            string? line;
            while ((line = await proc.StandardError.ReadLineAsync().ConfigureAwait(false)) is not null)
            {
                lock (tail)
                {
                    tail.Enqueue(line);
                    while (tail.Count > 20)
                    {
                        tail.Dequeue();
                    }
                }
            }
        });

        await Task.WhenAll(outTask, errTask).ConfigureAwait(false);
        await proc.WaitForExitAsync().ConfigureAwait(false);

        string stderr;
        lock (tail)
        {
            stderr = string.Join("\n", tail);
        }
        return new FlashResult
        {
            ExitCode = proc.ExitCode,
            SawDone = sawDone,
            Cancelled = cancelled,
            LastError = lastError,
            StderrTail = stderr,
        };
    }
}
