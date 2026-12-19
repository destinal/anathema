using System.ComponentModel;
using System.Diagnostics;
using System.Text;

namespace Anathema.Kit;

/// <summary>
/// Runs <c>anathema-flash write</c> with administrator rights. ShellExecute with the verb runas cannot redirect
/// output, so cmd.exe runs the helper and writes its output to a file in a private folder, and this class follows the file.
/// </summary>
public static class ElevatedWriter
{
    public const string DeclinedText = "Administrator access is needed to write the drive. Nothing was written.";

    private const int ErrorCancelled = 1223;

    public static string CmdPath => Path.Combine(Environment.SystemDirectory, "cmd.exe");

    public static async Task<FlashResult> RunAsync(
        string helper,
        IReadOnlyList<string> args,
        Action<FlashEvent> onEvent,
        TimeSpan? poll = null)
    {
        var interval = poll ?? TimeSpan.FromMilliseconds(100);

        string parameters;
        var dir = Path.Combine(Path.GetTempPath(), "anathema-" + Guid.NewGuid().ToString("N"));
        var outFile = Path.Combine(dir, "events.jsonl");
        try
        {
            parameters = CmdQuote.CmdParameters(helper, args, outFile);
        }
        catch (ArgumentException)
        {
            return new FlashResult
            {
                ExitCode = -1,
                StartError = "That drive's name has characters this app cannot pass on safely. Nothing was written.",
            };
        }

        try
        {
            Directory.CreateDirectory(dir);
            var psi = new ProcessStartInfo
            {
                FileName = CmdPath,
                Arguments = parameters,
                UseShellExecute = true,
                Verb = "runas",
                WindowStyle = ProcessWindowStyle.Hidden,
                WorkingDirectory = dir,
            };

            Process? proc;
            try
            {
                proc = Process.Start(psi);
            }
            catch (Win32Exception e) when (e.NativeErrorCode == ErrorCancelled)
            {
                return new FlashResult { ExitCode = -1, Declined = true, StartError = DeclinedText };
            }
            catch (Win32Exception)
            {
                return new FlashResult { ExitCode = -1, StartError = "Windows could not start the writer. Nothing was written." };
            }
            if (proc is null)
            {
                return new FlashResult { ExitCode = -1, StartError = "Windows could not start the writer. Nothing was written." };
            }

            using (proc)
            {
                return await Follow(proc, outFile, onEvent, interval).ConfigureAwait(false);
            }
        }
        finally
        {
            try
            {
                Directory.Delete(dir, recursive: true);
            }
            catch (Exception)
            {
                // best effort
            }
        }
    }

    private static bool Exited(Process p)
    {
        try
        {
            return p.HasExited;
        }
        catch (Exception)
        {
            return false;
        }
    }

    private static async Task<FlashResult> Follow(Process proc, string file, Action<FlashEvent> onEvent, TimeSpan interval)
    {
        FileStream? fs = null;
        var pending = new List<byte>();
        var buf = new byte[16 * 1024];
        FlashEvent? lastError = null;
        var sawDone = false;

        void Handle(string line)
        {
            var ev = FlashEvent.Parse(line);
            if (ev is null)
            {
                return;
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

        void Drain()
        {
            if (fs is null)
            {
                if (!File.Exists(file))
                {
                    return;
                }
                try
                {
                    fs = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                }
                catch (IOException)
                {
                    return;
                }
            }
            int n;
            while ((n = fs.Read(buf, 0, buf.Length)) > 0)
            {
                for (var i = 0; i < n; i++)
                {
                    if (buf[i] == (byte)'\n')
                    {
                        Handle(Encoding.UTF8.GetString(pending.ToArray()).TrimEnd('\r'));
                        pending.Clear();
                    }
                    else
                    {
                        pending.Add(buf[i]);
                    }
                }
            }
        }

        try
        {
            while (true)
            {
                Drain();
                if (sawDone || lastError is not null)
                {
                    break;
                }
                if (Exited(proc))
                {
                    await Task.Delay(interval).ConfigureAwait(false);
                    Drain();
                    break;
                }
                await Task.Delay(interval).ConfigureAwait(false);
            }
            if (pending.Count > 0)
            {
                Handle(Encoding.UTF8.GetString(pending.ToArray()).TrimEnd('\r'));
                pending.Clear();
            }
        }
        finally
        {
            fs?.Dispose();
        }

        // the process should end right after its last event
        var code = 1;
        try
        {
            if (proc.WaitForExit(3000))
            {
                code = proc.ExitCode;
            }
            else if (sawDone)
            {
                code = 0;
            }
        }
        catch (Exception)
        {
            code = sawDone ? 0 : 1;
        }
        if (sawDone && lastError is null)
        {
            code = 0;
        }

        return new FlashResult { ExitCode = code, SawDone = sawDone, LastError = lastError };
    }
}
