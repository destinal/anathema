using Anathema.Kit;
using Xunit;

namespace Anathema.Tests;

public class NameMatchTests
{
    private static Drive D(string id, string model, bool ok = true) =>
        new() { Id = id, Model = model, Size = 16_000_000_000, Ok = ok };

    [Fact]
    public void Model_must_match_exactly()
    {
        var d = D("2", "SanDisk Ultra");
        Assert.True(NameMatch.Matches(d, "SanDisk Ultra"));
        Assert.True(NameMatch.Matches(d, "  SanDisk Ultra  "));
        Assert.False(NameMatch.Matches(d, "sandisk ultra"));
        Assert.False(NameMatch.Matches(d, "SanDisk"));
        Assert.False(NameMatch.Matches(d, "2"));
        Assert.False(NameMatch.Matches(d, ""));
        Assert.False(NameMatch.Matches(d, null));
    }

    [Fact]
    public void Id_is_the_name_when_the_model_is_empty()
    {
        var d = D("PhysicalDrive3", "");
        Assert.Equal("PhysicalDrive3", d.DisplayName);
        Assert.True(NameMatch.Matches(d, "PhysicalDrive3"));
        Assert.False(NameMatch.Matches(d, "physicaldrive3"));

        var blank = D("PhysicalDrive4", "   ");
        Assert.Equal("PhysicalDrive4", blank.DisplayName);
    }

    [Fact]
    public void Empty_name_never_matches()
    {
        var d = D("", "");
        Assert.False(NameMatch.Matches(d, ""));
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
    }
}
