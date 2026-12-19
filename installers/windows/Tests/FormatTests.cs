using Anathema.Kit;
using Xunit;

namespace Anathema.Tests;

public class FormatTests
{
    [Theory]
    [InlineData(0L, "0 B")]
    [InlineData(1500L, "1.5 KB")]
    [InlineData(1_500_000L, "1.5 MB")]
    [InlineData(31_914_983_424L, "31.9 GB")]
    public void Bytes(long n, string expected)
    {
        Assert.Equal(expected, Format.Bytes(n));
    }

    [Fact]
    public void Progress_line_drops_unknown_parts()
    {
        Assert.Equal("", Format.ProgressLine(0, 0, TimeSpan.Zero));
        Assert.Equal("1 MB of 2 MB  /  50%  /  Estimating the time\u2026", Format.ProgressLine(1_000_000, 2_000_000, TimeSpan.FromSeconds(1)));
        Assert.Contains("about", Format.ProgressLine(1_000_000, 2_000_000, TimeSpan.FromSeconds(60)));
        Assert.Equal("2 MB of 2 MB  /  100%", Format.ProgressLine(2_000_000, 2_000_000, TimeSpan.FromSeconds(60)));
    }
}
