using Anathema.Kit;
using Xunit;

namespace Anathema.Tests;

public class NameMatchTests
{
    private static Drive D(string id, string model, bool ok = true) =>
        new() { Id = id, Model = model, Size = 16_000_000_000, Ok = ok, Serial = "SN0C41", Identity = "aa", Confirm = (model.Trim() + " 0C41").Trim() };

    [Fact]
    public void Model_and_serial_end_must_both_be_typed()
    {
        var d = D("2", "SanDisk Ultra");
        Assert.True(NameMatch.Matches(d, "SanDisk Ultra 0C41", new[] { d }));
        Assert.True(NameMatch.Matches(d, "  SanDisk Ultra 0C41  ", new[] { d }));
        Assert.True(NameMatch.Matches(d, "sandisk ultra 0c41", new[] { d }));
        Assert.False(NameMatch.Matches(d, "SanDisk Ultra", new[] { d }));
        Assert.False(NameMatch.Matches(d, "2", new[] { d }));
        Assert.False(NameMatch.Matches(d, "", new[] { d }));
        Assert.False(NameMatch.Matches(d, null, new[] { d }));
    }

    private sealed record Item(string Id, string Model, string Serial, string Confirm);
    private sealed record Case(string Name, Item[] Drives, int Selected, string Typed, string Result);
    private sealed record Table(Case[] Cases);

    /// <summary>The table the Mac tests run too.</summary>
    [Fact]
    public void Typed_confirmation_cases()
    {
        var json = File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "confirm-cases.json"));
        var table = System.Text.Json.JsonSerializer.Deserialize<Table>(json,
            new System.Text.Json.JsonSerializerOptions { PropertyNameCaseInsensitive = true })!;
        Assert.True(table.Cases.Length > 30);
        var wrong = new List<string>();
        foreach (var c in table.Cases)
        {
            var drives = c.Drives.Select(d => new Drive { Id = d.Id, Model = d.Model, Serial = d.Serial, Confirm = d.Confirm, Ok = true }).ToArray();
            var got = NameMatch.Check(drives[c.Selected], c.Typed, drives).ToString().ToLowerInvariant();
            if (got != c.Result)
            {
                wrong.Add(c.Name + ": " + got + ", wanted " + c.Result);
            }
        }
        Assert.Empty(wrong);
    }

    [Fact]
    public void Id_is_the_name_when_the_model_is_empty()
    {
        var d = D("PhysicalDrive3", "");
        Assert.Equal("PhysicalDrive3", d.DisplayName);

        var blank = D("PhysicalDrive4", "   ");
        Assert.Equal("PhysicalDrive4", blank.DisplayName);
    }

    [Fact]
    public void A_helper_that_does_not_say_what_to_type_confirms_nothing()
    {
        var d = new Drive { Id = "2", Model = "Stick", Ok = true };
        Assert.False(NameMatch.Matches(d, "", new[] { d }));
        Assert.False(NameMatch.Matches(d, "Stick", new[] { d }));
    }

    [Fact]
    public void Ok_false_drives_are_never_listed()
    {
        var lines = new[]
        {
            "{\"event\":\"disk\",\"id\":\"0\",\"model\":\"Internal SSD\",\"size\":512000000000,\"ok\":false,\"why\":\"This drive is inside this PC.\"}",
            "{\"event\":\"disk\",\"id\":\"2\",\"model\":\"Stick\",\"size\":16000000000,\"ok\":true}",
            "{\"event\":\"disk\",\"id\":\"3\",\"model\":\"Missing ok\",\"size\":16000000000}",
            "garbage",
        };
        var events = lines.Select(FlashEvent.Parse).Where(e => e is not null).Select(e => e!).ToList();
        var drives = DriveList.From(events);
        Assert.Single(drives);
        Assert.Equal("Stick", drives[0].Model);
        Assert.Empty(DriveList.AlikeFrom(events));
    }

    [Fact]
    public void Drives_that_look_the_same_are_kept_apart_from_those_to_choose()
    {
        var e = FlashEvent.Parse("{\"event\":\"disk\",\"id\":\"4\",\"model\":\"Twin\",\"size\":16000000000,\"ok\":false,\"reason\":\"not-alone\",\"why\":\"Leave only this one plugged in.\"}")!;
        Assert.Empty(DriveList.From(new[] { e }));
        Assert.Equal("Leave only this one plugged in.", Assert.Single(DriveList.AlikeFrom(new[] { e })).Why);
    }

    [Fact]
    public void Changed_drive_is_refused()
    {
        var picked = D("2", "Stick");
        Assert.True(DriveList.StillThere(picked, new[] { D("2", "Stick") }));
        Assert.False(DriveList.StillThere(picked, Array.Empty<Drive>()));
        Assert.False(DriveList.StillThere(picked, new[] { D("2", "Other stick") }));
        Assert.False(DriveList.StillThere(picked, new[] { new Drive { Id = "2", Model = "Stick", Size = 8_000_000_000, Ok = true } }));
        Assert.False(DriveList.StillThere(picked, new[] { D("2", "Stick", ok: false) }));
        // another stick of the same make, and one plugged in that ends in the same characters
        Drive Like(string identity, string confirm) => new() { Id = "2", Model = "Stick", Size = 16_000_000_000, Ok = true, Identity = identity, Confirm = confirm };
        Assert.True(DriveList.StillThere(picked, new[] { Like("aa", "Stick 0C41") }));
        Assert.False(DriveList.StillThere(picked, new[] { Like("bb", "Stick 0C41") }));
        Assert.False(DriveList.StillThere(picked, new[] { Like("aa", "Stick N0C41") }));
    }
}
