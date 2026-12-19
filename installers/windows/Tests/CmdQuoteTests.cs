using Anathema.Kit;
using Xunit;

namespace Anathema.Tests;

public class CmdQuoteTests
{
    [Theory]
    [InlineData("plain", "\"plain\"")]
    [InlineData("two words", "\"two words\"")]
    [InlineData("C:\\Users\\a b\\x.img", "\"C:\\Users\\a b\\x.img\"")]
    [InlineData("a&b|c<d>e^f", "\"a&b|c<d>e^f\"")]
    [InlineData("C:\\dir\\", "\"C:\\dir\\\\\"")]
    [InlineData("", "\"\"")]
    public void Wraps_in_quotes(string input, string expected)
    {
        Assert.Equal(expected, CmdQuote.Arg(input));
    }

    [Theory]
    [InlineData("say \"hi\"")]
    [InlineData("%PATH%")]
    [InlineData("line\nbreak")]
    public void Refuses_what_cannot_be_quoted(string input)
    {
        Assert.Throws<ArgumentException>(() => CmdQuote.Arg(input));
        Assert.False(CmdQuote.IsSafe(input));
    }

    [Fact]
    public void Builds_the_cmd_parameters()
    {
        var p = CmdQuote.CmdParameters(
            "C:\\Program Files\\Anathema\\anathema-flash.exe",
            new[] { "write", "--json", "--model", "SanDisk Ultra", "--size", "123" },
            "C:\\Users\\a\\AppData\\Local\\Temp\\anathema-1\\events.jsonl");
        Assert.Equal(
            "/c \"\"C:\\Program Files\\Anathema\\anathema-flash.exe\" \"write\" \"--json\" \"--model\" \"SanDisk Ultra\" \"--size\" \"123\" > \"C:\\Users\\a\\AppData\\Local\\Temp\\anathema-1\\events.jsonl\"\"",
            p);
        Assert.StartsWith("/c \"\"", p);
        Assert.EndsWith("\"\"", p);
    }

    [Fact]
    public void Cmd_path_is_the_system_one()
    {
        Assert.EndsWith("cmd.exe", ElevatedWriter.CmdPath);
        Assert.True(Path.IsPathRooted(ElevatedWriter.CmdPath));
    }
}
