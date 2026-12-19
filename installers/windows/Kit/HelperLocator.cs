namespace Anathema.Kit;

public static class HelperLocator
{
    public static string FileName => OperatingSystem.IsWindows() ? "anathema-flash.exe" : "anathema-flash";

    /// <summary>The helper next to the app executable, else the path in the environment variable ANATHEMA_FLASH.</summary>
    public static string? Find(string? appDirectory = null, string? envValue = null)
    {
        var dir = appDirectory ?? AppContext.BaseDirectory;
        var beside = Path.Combine(dir, FileName);
        if (File.Exists(beside))
        {
            return beside;
        }
        var env = envValue ?? Environment.GetEnvironmentVariable("ANATHEMA_FLASH");
        if (!string.IsNullOrWhiteSpace(env) && File.Exists(env))
        {
            return Path.GetFullPath(env);
        }
        return null;
    }

    /// <summary>Where downloads are kept: %LOCALAPPDATA%\Anathema\flash. Always passed to the helper explicitly.</summary>
    public static string DefaultCache()
    {
        var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        if (string.IsNullOrEmpty(local))
        {
            local = Path.GetTempPath();
        }
        return Path.Combine(local, "Anathema", "flash");
    }
}
