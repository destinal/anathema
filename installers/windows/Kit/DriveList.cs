namespace Anathema.Kit;

/// <summary>Turns a batch of events into the drives a person may choose from.</summary>
public static class DriveList
{
    /// <summary>Only drives with <c>ok: true</c>, in the order the helper sent them. Drives with ok false are never shown.</summary>
    public static List<Drive> From(IEnumerable<FlashEvent> events)
    {
        var list = new List<Drive>();
        foreach (var e in events)
        {
            if (e.Kind == "disk" && e.Disk is { Ok: true } d)
            {
                list.Add(d);
            }
        }
        return list;
    }

    /// <summary>The picked drive is still there, still ok, with the same model and size.</summary>
    public static bool StillThere(Drive picked, IEnumerable<Drive> fresh)
    {
        foreach (var d in fresh)
        {
            if (d.Ok && d.SameAs(picked))
            {
                return true;
            }
        }
        return false;
    }

    /// <summary>A short text that changes when the list a person sees changes (so views rebuild only then).</summary>
    public static string Signature(IEnumerable<Drive> drives) =>
        string.Join("|", drives.Select(d => d.Id + "\u001f" + d.Model + "\u001f" + d.Size + "\u001f" + string.Join(",", d.Volumes)));
}
