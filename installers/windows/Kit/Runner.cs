namespace Anathema.Kit;

/// <summary>What the controller needs from the helper. Tests put a fake in its place.</summary>
public interface IFlashRunner
{
    /// <summary>Runs a command that needs no administrator (fetch, disks).</summary>
    Task<FlashResult> RunAsync(IReadOnlyList<string> args, Action<FlashEvent> onEvent, CancellationToken ct);

    /// <summary>Runs <c>write</c>, with administrator rights unless the fake drive hook is set.</summary>
    Task<FlashResult> WriteAsync(IReadOnlyList<string> args, Action<FlashEvent> onEvent);
}

/// <summary>The real thing: the helper program on disk.</summary>
public sealed class HelperRunner : IFlashRunner
{
    private readonly string _helper;
    private readonly IDictionary<string, string?> _env;
    private readonly bool _skipElevation;

    /// <param name="helper">Full path of anathema-flash.exe.</param>
    /// <param name="env">Extra environment for the child (test hooks). Null values remove a variable.</param>
    public HelperRunner(string helper, IDictionary<string, string?>? env = null)
    {
        _helper = helper;
        _env = env ?? new Dictionary<string, string?>();
        string? fake;
        if (!_env.TryGetValue("ANATHEMA_FLASH_FAKE_DISK", out fake))
        {
            fake = Environment.GetEnvironmentVariable("ANATHEMA_FLASH_FAKE_DISK");
        }
        _skipElevation = !string.IsNullOrEmpty(fake);
    }

    public bool SkipsElevation => _skipElevation;

    public Task<FlashResult> RunAsync(IReadOnlyList<string> args, Action<FlashEvent> onEvent, CancellationToken ct) =>
        Flasher.RunAsync(_helper, args, _env, onEvent, ct);

    public Task<FlashResult> WriteAsync(IReadOnlyList<string> args, Action<FlashEvent> onEvent)
    {
        if (_skipElevation)
        {
            return Flasher.RunAsync(_helper, args, _env, onEvent, CancellationToken.None);
        }
        return ElevatedWriter.RunAsync(_helper, args, onEvent);
    }
}
