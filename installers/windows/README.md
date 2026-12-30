# Anathema USB installer for Windows

A WinUI 3 app (Windows App SDK, C#, .NET 8) that puts the Anathema online installer (a live image of about 150 MB) on a
USB drive. It follows `apps/shared/FLASHER.md` for behaviour and `apps/shared/DESIGN.md` for looks and words. x64 only,
unpackaged and self-contained: no MSIX, no Store, no certificate. Unzip and run `Anathema.exe`.
It is the only program in the unpacked folder, beside the licences and the folder `files` with everything else.

The app does no downloading, checking or writing itself. It runs `anathema-flash.exe` (`crates/anathema-flash`) as a
child process and shows its events: `fetch`, `disks`, and `write`, the only step run with administrator rights
(`cmd.exe` through `ShellExecute` with `runas`, output followed through a file in a private folder under `%TEMP%`).

The Choose drive screen has "Also put macOS on this drive", off by default and shown only when
`anathema-flash.exe macos-info` says the copy is available. The copy is downloaded (`fetch --macos`) when a drive is
chosen with the box ticked, and passed to `write` as `--macos PATH`.

The helper is found next to the app (`files\Anathema.exe`), then at the path in `ANATHEMA_FLASH`.

## Layout

    App/    WinUI 3 window (thin XAML over the controller), assembly name Anathema
    Kit/    all the logic, no UI types: event parser, Flasher, ElevatedWriter, Controller, auto mode
    Tests/  xunit tests for the Kit

## Build and test

On Windows with the .NET 8 SDK:

    dotnet build Anathema.sln -c Release
    dotnet test Tests/Anathema.Tests.csproj

`Kit` and `Tests` are plain `net8.0` and also build on macOS and Linux. The tests that run the real flasher need a DEBUG
build of `anathema-flash` (release builds ignore the test hooks) and skip with a note when `ANATHEMA_FLASH` is not set:

    cargo build -p anathema-flash
    set ANATHEMA_FLASH=C:\path\to\target\debug\anathema-flash.exe
    dotnet test Tests/Anathema.Tests.csproj

They make a signed test release with `anathema-flash test-release`, use a plain file as the drive
(`ANATHEMA_FLASH_FAKE_DISK`, which also skips the administrator prompt), run fetch, disks and write through the
controller and compare the SHA-256 of the file.

## Make the package

Build `anathema-flash.exe` yourself (the script never runs cargo), then in PowerShell 5.1 or newer:

    .\build.ps1 -Flash ..\..\target\release\anathema-flash.exe -Out dist -Version 0.2.0

This runs `dotnet publish App -c Release -r win-x64 --self-contained true -p:WindowsPackageType=None
-p:PublishSingleFile=false`, publishes the app into `files\`, takes out the folders of languages it has no words in and the two programs of .NET and
the Windows App SDK that it never starts, copies the helper next to the app, builds the `Anathema.exe` of the top folder
(`Launcher\`), adds `LICENSE`, `THIRD_PARTY.txt` and `THIRD_PARTY_CRATES.txt`, and writes
`dist\Anathema-windows-x64-VERSION.zip`.

## Auto mode (CI)

`Anathema.exe --autorun` (or `ANATHEMA_FLASH_AUTORUN=1`) runs the whole flow with no window and no clicks: it takes the
first drive that is `ok`, types its name and writes. It exits 0 at Done and 1 on any failure. When
`ANATHEMA_FLASH_AUTORUN_LOG` is set, the next steps (or the failure) are written to that file. With
`ANATHEMA_FLASH_FAKE_DISK` set (debug helper only) no administrator prompt appears.

## Why a small program on top, and not one single file

A single file (`PublishSingleFile`) would unpack itself into a folder under `%TEMP%` at its first start: a slower first
start, a helper that is then run as administrator from a folder any program of the user can write to, and the shape
that virus scanners distrust most. WinUI 3 also needs its own resource files found at run time, which is easy to break
that way. The launcher is a few lines of C# on the .NET Framework that Windows already has: nothing is unpacked, the
app and the helper stay ordinary files with their own paths, and the app itself runs as before.
`test-package.ps1` unpacks the zip as a person would and checks all of it.
