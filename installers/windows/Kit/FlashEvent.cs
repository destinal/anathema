using System.Text.Json;

namespace Anathema.Kit;

/// <summary>One drive from a <c>disk</c> event.</summary>
public sealed class Drive
{
    public string Id { get; init; } = "";
    public string Model { get; init; } = "";
    public long Size { get; init; }
    public string Bus { get; init; } = "";
    public bool Removable { get; init; }
    public bool System { get; init; }
    public bool Ok { get; init; }
    public string Why { get; init; } = "";
    public string Reason { get; init; } = "";
    public IReadOnlyList<string> Volumes { get; init; } = Array.Empty<string>();
    public int Partitions { get; init; }

    /// <summary>What the person types to confirm: the model, or the id when the model is empty.</summary>
    public string DisplayName
    {
        get
        {
            var m = Model.Trim();
            return m.Length == 0 ? Id : m;
        }
    }

    /// <summary>The same physical drive as before: same id, model and size.</summary>
    public bool SameAs(Drive other) =>
        Id == other.Id && Model == other.Model && Size == other.Size;
}

/// <summary>One line of <c>anathema-flash --json</c> output.</summary>
public sealed class FlashEvent
{
    public string Kind { get; init; } = "";

    // step
    public string Id { get; init; } = "";
    public string Title { get; init; } = "";

    // progress
    public long Done { get; init; }
    public long Total { get; init; }
    public string Unit { get; init; } = "";

    // log, warn, error
    public string Text { get; init; } = "";

    // error
    public string Code { get; init; } = "";
    public string Hint { get; init; } = "";

    // fetched
    public string Path { get; init; } = "";
    public string Sha256 { get; init; } = "";
    public string Version { get; init; } = "";

    // next
    public IReadOnlyList<string> Steps { get; init; } = Array.Empty<string>();

    // disk
    public Drive? Disk { get; init; }

    /// <summary>
    /// Parses one stdout line. Returns null for blank lines, lines that are not JSON, JSON that is not an object,
    /// and events this app does not know. Unknown fields are ignored.
    /// </summary>
    public static FlashEvent? Parse(string? line)
    {
        if (string.IsNullOrWhiteSpace(line))
        {
            return null;
        }
        try
        {
            using var doc = JsonDocument.Parse(line);
            var root = doc.RootElement;
            if (root.ValueKind != JsonValueKind.Object)
            {
                return null;
            }
            var kind = Str(root, "event");
            switch (kind)
            {
                case "step":
                    return new FlashEvent { Kind = kind, Id = Str(root, "id"), Title = Str(root, "title") };
                case "progress":
                    return new FlashEvent { Kind = kind, Done = Num(root, "done"), Total = Num(root, "total"), Unit = Str(root, "unit") };
                case "log":
                case "warn":
                    return new FlashEvent { Kind = kind, Text = Str(root, "text") };
                case "disk":
                    return new FlashEvent { Kind = kind, Disk = ParseDrive(root) };
                case "fetched":
                    return new FlashEvent { Kind = kind, Path = Str(root, "path"), Sha256 = Str(root, "sha256"), Version = Str(root, "version") };
                case "next":
                    return new FlashEvent { Kind = kind, Steps = StrList(root, "steps") };
                case "error":
                    return new FlashEvent { Kind = kind, Code = Str(root, "code"), Text = Str(root, "text"), Hint = Str(root, "hint") };
                case "done":
                    return new FlashEvent { Kind = kind };
                default:
                    return null;
            }
        }
        catch (JsonException)
        {
            return null;
        }
    }

    private static Drive ParseDrive(JsonElement e)
    {
        var parts = 0;
        if (e.TryGetProperty("partitions", out var p) && p.ValueKind == JsonValueKind.Array)
        {
            parts = p.GetArrayLength();
        }
        return new Drive
        {
            Id = Str(e, "id"),
            Model = Str(e, "model"),
            Size = Num(e, "size"),
            Bus = Str(e, "bus"),
            Removable = Bool(e, "removable"),
            System = Bool(e, "system"),
            Ok = Bool(e, "ok"),
            Why = Str(e, "why"),
            Reason = Str(e, "reason"),
            Volumes = StrList(e, "volumes"),
            Partitions = parts,
        };
    }

    private static string Str(JsonElement e, string name) =>
        e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() ?? "" : "";

    private static long Num(JsonElement e, string name) =>
        e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.Number && v.TryGetInt64(out var n) ? n : 0;

    private static bool Bool(JsonElement e, string name) =>
        e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.True;

    private static List<string> StrList(JsonElement e, string name)
    {
        var list = new List<string>();
        if (e.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.Array)
        {
            foreach (var item in v.EnumerateArray())
            {
                if (item.ValueKind == JsonValueKind.String)
                {
                    list.Add(item.GetString() ?? "");
                }
            }
        }
        return list;
    }
}
