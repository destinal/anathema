using System.Text;

namespace Anathema.Kit;

public enum TypedResult
{
    Accepted,
    Incomplete,
    Wrong,
    Alike,
}

/// <summary>
/// The typed confirmation. Capitals, spaces at the ends and characters that look alike (0 O, 1 I l, 2 Z, 5 S, 8 B) are
/// forgiven while only the picked drive can be meant; the helper is still given its own text. The same rule as
/// Safety.swift, with the cases of apps/shared/confirm-cases.json.
/// </summary>
public static class NameMatch
{
    /// <param name="attached">Every drive that is listed; the picked one may be among them.</param>
    public static TypedResult Check(Drive drive, string? typed, IEnumerable<Drive> attached)
    {
        var asked = Tidy(drive.Confirm);
        var entry = Tidy(typed ?? "");
        if (asked.Length == 0)
        {
            return TypedResult.Incomplete;
        }
        if (string.Equals(entry, asked, StringComparison.Ordinal))
        {
            return TypedResult.Accepted;
        }
        var loose = Fold(entry);
        if (string.Equals(loose, Fold(asked), StringComparison.Ordinal))
        {
            return attached.Any(d => d.Id != drive.Id && CouldMean(loose, d)) ? TypedResult.Alike : TypedResult.Accepted;
        }
        return entry.EnumerateRunes().Count() < asked.EnumerateRunes().Count() ? TypedResult.Incomplete : TypedResult.Wrong;
    }

    public static bool Matches(Drive drive, string? typed, IEnumerable<Drive> attached) =>
        Check(drive, typed, attached) == TypedResult.Accepted;

    private static string Tidy(string s)
    {
        s = s.Trim();
        try
        {
            return s.Normalize(NormalizationForm.FormC);
        }
        catch (ArgumentException)
        {
            return s; // half a surrogate pair, pasted
        }
    }

    private static string Fold(string s) => string.Create(Tidy(s).Length, Tidy(s), static (to, from) =>
    {
        for (var i = 0; i < from.Length; i++)
        {
            to[i] = char.ToLowerInvariant(from[i]) switch
            {
                '0' => 'o',
                '1' or 'i' => 'l',
                '2' => 'z',
                '5' => 's',
                '8' => 'b',
                var c => c,
            };
        }
    });

    /// <summary>Whether the folded entry also reads as <paramref name="d"/>: its text, or its name and any end of its serial number.</summary>
    private static bool CouldMean(string loose, Drive d)
    {
        if (string.Equals(loose, Fold(d.Confirm), StringComparison.Ordinal))
        {
            return true;
        }
        var start = Fold(d.DisplayName) + " ";
        if (!loose.StartsWith(start, StringComparison.Ordinal))
        {
            return false;
        }
        var rest = loose[start.Length..];
        var serial = new string(d.Serial.Where(char.IsAsciiLetterOrDigit).ToArray());
        return rest.Length > 0 && Fold(serial).EndsWith(rest, StringComparison.Ordinal);
    }
}
