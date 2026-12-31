#!/usr/bin/perl
# prebuild.pl [-j N] [-o DIR] MODULE...: compile the SDK's Swift interfaces the named modules need, once, into the toolchain.
# Without them every new package compiles Swift, Foundation and so on again for itself: minutes each time.
use strict; use warnings; use POSIX ':sys_wait_h'; use File::Path 'make_path'; use File::Copy; use Time::HiRes 'time';
my $clt = $ENV{CLT} || '/Library/Developer/CommandLineTools';
my $sdk = $ENV{SDKROOT} || `xcrun --sdk macosx --show-sdk-path`; chomp $sdk;
my ($jobs, $out) = (int(`sysctl -n hw.ncpu`), undef); my @want;
while (@ARGV) { my $a = shift; if ($a eq '-j') { $jobs = shift } elsif ($a eq '-o') { $out = shift } else { push @want, $a } }
my $ver = `plutil -extract Version raw -o - '$sdk/SDKSettings.plist'`; chomp $ver; die "no SDK in $sdk\n" unless $ver =~ /^\d+\.\d+/;
$out ||= "$clt/usr/lib/swift/macosx/prebuilt-modules/$ver";
my $arch = 'x86_64-apple-macos';
sub interface {
  my $m = shift;
  for my $d ("$sdk/usr/lib/swift/$m.swiftmodule", "$sdk/System/Library/Frameworks/$m.framework/Modules/$m.swiftmodule",
             "$sdk/System/Library/SubFrameworks/$m.framework/Modules/$m.swiftmodule") {
    return "$d/$arch.swiftinterface" if -e "$d/$arch.swiftinterface";
  }
}
my (%dep, %file); my @todo = ('Swift', 'SwiftOnoneSupport', '_Concurrency', '_StringProcessing', @want);
sub gather { while (defined(my $m = shift @todo)) {
  next if $dep{$m}; my $f = interface($m) or next; $file{$m} = $f; $dep{$m} = {};
  open my $h, '<', $f or die "$f: $!";
  while (<$h>) { if (/^(?:\@\S+ |public |package )*import (?:\w+ )?(\w+)/ && $1 ne $m) { $dep{$m}{$1} = 1; push @todo, $1 } }
  $dep{$m}{Swift} = 1 if $m ne 'Swift';
}
for my $m (keys %dep) { delete $dep{$m}{$_} for grep { !$dep{$_} } keys %{$dep{$m}} } }
# Overlays that come in through C headers (AppKit's headers -> QuartzCore) stand in no import line. The compiler leaves what it had to build itself in the cache: take those in too.
sub overlays { opendir my $h, shift or return; push @todo, grep { !$dep{$_} } map { /^(\w+)-[0-9A-Z]+\.swiftmodule$/ ? $1 : () } readdir $h; my $n = keys %dep; gather(); return keys(%dep) - $n }
gather();
make_path($out); my $cache = $ENV{PRECACHE} || "$out.cache"; make_path($cache);
copy("$sdk/System/Library/CoreServices/SystemVersion.plist", "$out/SystemVersion.plist");
overlays($cache); my (%done, %run, %bad); my $n = keys %dep; my $t0 = time; print "$n modules, $jobs at a time\n"; $| = 1;
while (keys(%done) + keys(%bad) < $n || ($n += overlays($cache)) > keys(%done) + keys(%bad)) {
  for my $m (sort keys %dep) {
    last if keys %run >= $jobs; next if $done{$m} || $bad{$m} || grep { $_->[0] eq $m } values %run;
    next if grep { !$done{$_} && !$bad{$_} } keys %{$dep{$m}};
    my $dir = "$out/$m.swiftmodule"; if (-s "$dir/$arch.swiftmodule") { $done{$m} = 1; next }
    make_path($dir); my $pid = fork; die "fork: $!" unless defined $pid;
    if (!$pid) {
      open STDOUT, '>', "$cache/$m.log"; open STDERR, '>&', \*STDOUT;
      exec "$clt/usr/bin/swift-frontend", '-frontend', '-compile-module-from-interface', '-target', "$arch$ver", '-sdk', $sdk, '-module-name', $m, ($m eq 'Swift' ? '-parse-stdlib' : ()),
        '-module-cache-path', $cache, '-prebuilt-module-cache-path', $out, '-serialize-parseable-module-interface-dependency-hashes', '-suppress-warnings',
        '-o', "$dir/$arch.new", $file{$m}; exit 127;
    }
    $run{$pid} = [$m, time];
  }
  next if !%run; my $p = waitpid(-1, 0); my $r = delete $run{$p} or next; my ($m, $t) = @$r; my $rc = $?; my $d = "$out/$m.swiftmodule";
  if ($rc == 0 && rename("$d/$arch.new", "$d/$arch.swiftmodule")) { $done{$m} = 1 } else { $bad{$m} = 1; rmdir $d }
  printf "%6.1f s at %6.1f  %s%s\n", time - $t, time - $t0, $m, $bad{$m} ? " FAILED ($rc), see $cache/$m.log" : '' if $bad{$m} || time - $t > 5;
}
printf "%d built, %d failed, %.0f s\n", scalar(keys %done), scalar(keys %bad), time - $t0; exit(%bad ? 1 : 0);
