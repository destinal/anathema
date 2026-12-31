#!/usr/bin/perl
# state-macro.pl on|off SDK      makes `@State` compile without Xcode, or puts Apple's file back
#
# The 27.3 SDK declares SwiftUI's State twice: as the property wrapper every earlier SDK has, and as a macro. The compiler takes the
# macro, and the program behind it (SwiftUIMacros) comes with Xcode only, so with the Command Line Tools alone no `@State var`
# compiles. "on" takes the declarations of the macro out of one text file of the SDK on this Mac; the wrapper stays and does the
# work. Apple's file stays beside it, "off" puts it back. Only a file that looks exactly as expected is changed.
# Exit: 0 done or nothing to do, 3 the file looks different and was left alone, 1 any other failure.
use strict; use warnings;
my ($do, $sdk) = @ARGV; die "state-macro.pl on|off SDK\n" unless @ARGV == 2 && $do =~ /\A(?:on|off)\z/;
my $f = "$sdk/System/Library/Frameworks/SwiftUICore.framework/Versions/A/Modules/SwiftUICore.swiftmodule/x86_64-apple-macos.swiftinterface";
my $kept = "$f.apple-original";

sub refuse { print "SwiftUI's \@State: $_[0]\n"; exit 3 }
sub get { my $p = shift; open(my $h, '<:raw', $p) or die "$p: $!\n"; local $/; my $t = <$h>; close $h; return defined $t ? $t : '' }
sub put {
    my ($p, $t) = @_; my @s = stat $f or die "$f: $!\n";
    open(my $h, '>:raw', "$p.new") or die "$p: $!\n"; print $h $t or die "$p: $!\n"; close $h or die "$p: $!\n";
    chmod($s[2] & 07777, "$p.new") or die "$p: $!\n"; $> == 0 and chown(@s[4, 5], "$p.new"); rename("$p.new", $p) or die "$p: $!\n";
}
# (what the file is, the text without the macro): "apple" with the macro as we know it, "changed" without it, else ""
sub kind {
    my $t = shift; my $all = () = $t =~ /\bmacro State\b/g;
    return '' unless 1 == (() = $t =~ /^\@frozen \@propertyWrapper public struct State<Value> : /mg);
    return ('changed', $t) if !$all && index($t, '"StateMacro"') < 0;
    my $n = $t =~ s/^(?:\@attached\((?:[^()\n]|\([^()\n]*\))*\) )+public macro State(?:<Value>)?\([^\n]*\) = #externalMacro\(\n    module: "SwiftUIMacros", type: "StateMacro"\n\)\n//mg;
    return $n == 3 && $all == 3 && index($t, '"StateMacro"') < 0 ? ('apple', $t) : '';
}

-f $f && !-l $f or refuse("this SDK has no $f. Nothing was changed.");
my ($now, $without) = kind(get($f));
my ($old, $made) = -f $kept ? kind(get($kept)) : ('', '');
if ($do eq 'on') {
    if ($now eq 'apple') {      # also after the tools were updated: then the kept file is the old one
        put($kept, get($f)); put($f, $without); print "changed $f, Apple's file is beside it\n";
    } elsif ($now eq 'changed') { print "already changed\n" }
    else { refuse("the file is not as expected and was left alone: $f") }
} else {
    if ($now eq 'apple') { unlink $kept; print "it is Apple's file\n" }
    elsif ($now eq 'changed' && $old eq 'apple' && $made eq $without) { rename($kept, $f) or die "$f: $!\n"; print "Apple's file is back: $f\n" }
    else { refuse("the file or Apple's file beside it is not as expected, both were left alone: $f") }
}
