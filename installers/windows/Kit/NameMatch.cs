namespace Anathema.Kit;

/// <summary>The typed confirmation: it must equal the drive's name exactly (spaces around it are ignored).</summary>
public static class NameMatch
{
    public static bool Matches(Drive drive, string? typed)
    {
        if (typed is null)
        {
            return false;
        }
        var name = drive.DisplayName;
        if (name.Length == 0)
        {
            return false;
        }
        return string.Equals(typed.Trim(), name, StringComparison.Ordinal);
    }
}
