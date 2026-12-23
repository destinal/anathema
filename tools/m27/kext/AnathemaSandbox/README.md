# AnathemaSandbox

Our own (MIT) "Sandbox" MAC policy for macOS 27.3 on PCs. 27.3's KDK ships Apple's Sandbox.kext for arm64 only, so
this kext takes its bundle id (com.apple.security.sandbox) and its interface: Apple's x86_64 Quarantine.kext links
against it, the containers are real, and since phase 1 of the evaluator it reads the compiled profiles processes
apply. Everything is written from the security clean room's specs and public xnu headers.

## The profile evaluator (phase 1)

- `sbeval.h` parses the compiled profile call 0 hands the kernel (header, operation count 0xCC, tables, nodes, path
  and regex data) and walks it for one operation. Byte-identical profiles share one copy; a process keeps its profile
  over fork and exec; the same profile again is 0, a different one is EPERM when enforcing (`procs.h`).
- Hooks that ask it: `vnode_check_open` (file-read-data / file-write-data), `create`, `unlink`, `rename`, `exec`,
  `truncate`, and those of the table below. Call 2 with an operation asks the TARGET process's profile (mach-lookup for launchd, preferences for
  cfprefsd, notifications for notifyd: those daemons enforce the answer).
- Report-only by default: a denial is logged and allowed. Each first (process name, operation, path) prints
  `AnathemaSandbox: would deny(errno) proc(pid) operation path | node N of own flags ... unsure ...`, rate-limited;
  all of them, with counts, are in `sysctl security.mac.sandbox.denies`; counters in `sysctl security.mac.sandbox.eval`.
- Boot args: `ansb_enforce=1` returns the denials (`ansb_enforce_proc=NAME[,NAME...]` limits that to processes of these names);
  siriactionsd, which exits unless its own sandbox denies its profile cache, is enforced anyway (`ansb_enforce_self=0`
  leaves it in report mode);
  a name of more than 16 characters matches by its first 16, all the kernel keeps. An `ansb_` argument this kext does not
  know, a list that was cut, a list without `ansb_enforce=1`, and names no process with a profile had after three minutes
  are said with `***` in the kernel log; the eval sysctl shows `NOT SEEN:` names;
  `ansb_eval=0` switches the evaluator off (the kext then answers exactly as before it).
- Extensions (spec/14 §3, `ext.h`): call 5 issues a token signed with HMAC-SHA256 under a key drawn at every boot
  (the issuer's own profile must allow file-/mach-/iokit-/generic-issue-extension), call 6 checks the signature and the
  pid binding and adds the extension to the consumer's set (shared with a fork child until one of them changes it, kept over exec), calls 7 / 80
  release it. A file extension covers its path, its subtree and the ".sb-" atomic-save files beside it. A generic one covers
  every question of a rule that asks for its class. A process holds at
  most 4096 of them and 2 MB (then call 6 is ENOMEM; "ext_full" in the eval sysctl counts it); every lookup goes
  through an index. A token bound to a process is refused by every other one; `ansb_ext_bind=0` only logs that (for a
  userspace translated before m27aot passed audit tokens by value). With
  `ansb_eval=0` calls 5 / 6 hand out the old placeholders.
- `unsure` in a line says the answer may differ from Apple's kernel: filter 0xNN (a filter the evaluator does not
  compute), base (a delegation with no base profile), and the other bits in `sbeval.h`.
- `sysctl -b security.mac.sandbox.profile` returns the last profile loaded (or the one of `profile_pid`). It is built
  from Apple's SBPL: keep such dumps on the test machine, never commit one.

### The other hooks

Each was compared with genuine 27.3 from outside: a program confined by one rule at a time does the operation, there and
here. What is asked, and about what:

| hook | operation | subject and notes |
|---|---|---|
| socket connect | network-outbound | remote = the address given, local = the socket's own ("localhost" while not bound), socket-domain/-type/-protocol; control-name for a kernel control. "localhost" is any address of this computer's interfaces, not all of 127/8. AF_UNIX sockets are never asked about here (their file is) |
| socket bind | network-bind | local = the address given (0.0.0.0 and :: are "localhost" too); no remote side |
| socket listen, receive | network-inbound | local = the socket's own address; no remote side. Receive only on a socket that is not connected (an open UDP port) |
| socket send with an address | network-outbound | as connect; a send on a connected socket is not asked again |
| flow connect, listen (Network.framework without a socket) | network-outbound, network-inbound | only the side the kernel names: remote for connect, local for listen |
| unix socket connect, sendto | network-outbound | its file: path, vnode-type SOCKET. socket-domain and the like match nothing. A socketpair is not asked |
| unix socket bind | network-bind | the file it makes, vnode-type SOCKET; file-write-create is asked too |
| get / expose a task port | mach-task-name, -inspect, -read, mach-priv-task-port by flavor | target = how the process relates to the asking one. A process's own name, inspect and read port are not asked about, its control port is |
| IOKit open | iokit-open-service about the service, then iokit-open-user-client about the user client | iokit-registry-entry-class and iokit-user-client-class = its class or any it inherits from; iokit-connection = the user client's own class; iokit-user-client-type only for iokit-open-service (there it matches nothing for the user client) |
| IOKit get property, all properties | iokit-get-properties | iokit-property and the entry's class (as above). A refused property reads as not there; from "all properties" just that one is missing. nvram-get for the NVRAM entry is not asked |
| IOKit set properties | iokit-set-properties | once for each property: iokit-property and the entry's class |
| mmap of a file with PROT_EXEC (every dylib) | file-map-executable | the file. Making an existing mapping executable is not asked |
| mmap with MAP_JIT | dynamic-code-generation | no subject; the caller sees EINVAL, as there. Other executable anonymous memory is not asked |
| stat (not fstat) | file-read-metadata | the file |
| readlink, and each lookup that follows a link | file-read-metadata | the link itself |
| getattrlist | file-read-metadata | the file; the files of a getattrlistbulk are not asked about (the directory's open was) |
| access, attribute "user access" | file-read-data for R_OK, file-write-data for W_OK, process-exec* for X_OK on a file | the file. Nothing for F_OK, X_OK on a directory and the extended bits |
| getxattr; listxattr | file-read-xattr; file-read-metadata | the file, and xattr = the name (getxattr) |
| setxattr, removexattr | file-write-xattr | the file, and xattr = the name; also for com.apple.FinderInfo |
| chmod | file-write-mode | the file. Not done: with file-write-setugid refused 27.3 lets chmod 4755 succeed and quietly leaves the set-id bits out; here they are set |
| chflags, and attribute "flags" | file-write-flags | the file |
| utimes | file-write-times | the file (utimensat goes through setattrlist) |
| chown | file-write-owner | the file |
| setting an acl | file-write-acl | the file |
| setattrlist (utimensat too) | file-write-finderinfo for Finder info, file-write* for any other attribute | the file |
| link | file-link (both names), file-write-create (the new one) | and refused when the profile says no to any file operation (nor execute, nor snapshot) for the file and yes for the new name: a link must not open what the first name keeps shut |
| clonefile | file-clone, file-read-data (the file), file-write-create (the copy) | and as link, for file-read-data, -metadata and -xattr |
| rename with RENAME_SWAP | file-write-unlink and file-write-create | both files |
| flock, fcntl locks, O_SHLOCK, O_EXLOCK | file-lock | the file; not for F_GETLK |
| every path lookup | file-test-existence | the path as text, made absolute, "." and ".." removed, and each directory a ".." leaves; links not followed (asked again for what a link says); vnode filters do not match |

`sysctl security.mac.sandbox.ops` counts, per operation, how often it was asked, how often the profile allows it whatever
it is about (then nothing is fetched), how often the answer was no, and the time the asking took.

## Built-in and platform profiles

Apple's built-in profiles and its platform profile are compiled blobs inside Apple's Sandbox.kext (spec/14 §4). They
are Apple's bytes: they are never put in git, and phase 1 needs neither:

- the platform profile: the evaluator takes it as a parameter (`anx_sb_check(platform, own, ...)`) and is passed none,
  which is "allow" for that step, as before. When it is needed it will be read at run time from the installed system
  and used only if its SHA-256 matches a pinned value (as NVClean does with firmware); a missing or different one is
  skipped with a log line, never a failure.
- built-ins (as base profiles or by name through call 1): none are loaded. A profile that names a base still loads;
  its "delegate" answers then deny, marked `unsure base` in report mode. Call 1 still only records the process for
  a 27.3 built-in name and is EINVAL for any other; call 22 ("is there a built-in X") answers 0 only for the 14 names
  of 27.3's collection, ENOENT otherwise. Answering 0 for every name made libsandbox hand siriactionsd's own profile
  (com.apple.siriactionsd.sb) to call 1 as a built-in, so nothing was applied; now it compiles it and uses call 0.
- the posix_spawn "Sandbox" attribute (spec/17 §1): xpcproxy passes it when it starts a launchd job with a sandbox
  profile or container (app extensions: "application", "plugin", an extension point's name; the container id is a
  bundle id). At exec (`cred_label_update_execve`, entered only for execs that carry it) the kext checks its layout
  (0x450 bytes, EINVAL otherwise), reads the new image's entitlements from its code signature's XML (`../shared/plist.h`, AnathemaAMFI's reader: every
  legal spelling, and XML that does not parse is EINVAL, not "no entitlements") (the process
  still answers for the old image there, and the vnode entitlement dictionary is filled only by Apple's AMFI: with
  it every extension looked unsandboxed and was killed) and takes the profile name from the entitlement
  com.apple.private.sandbox.profile(:macos) first, then from the attribute. An app-sandboxed process (or an iOS app)
  gets nothing applied: name and container id are kept for secinitd, which reads the name with call 51 (selector 0;
  1 = container id; ENODATA when there is none) and picks its .sb. Any other process gets the built-in of that name
  (recorded, as call 1), and a name that is no built-in kills the exec with EINVAL, as on a Mac (the VoiceMemos Spotlight
  index extension, which has no app-sandbox entitlement, is one: on a Mac it cannot run either, spec/17 §3). A
  sandboxed spawner needs com.apple.private.security.sandbox-spawnattrs to pass the attribute (EPERM). Every exec
  with an attribute prints `AnathemaSandbox: exec pid N path: spawn attribute name ... -> decision`.
  `ansb_spawnattr=0` refuses nothing (only logs). Not done: the entitlement alone (no attribute) does not apply a
  built-in at exec yet; "uuid:" runtime profiles (call 59) are not kept; a built-in's container id is not kept.
- call 75 (spec/17 §2.3) registers a protected app container (directory fd; needs
  com.apple.private.security.appcontainer-authority, else EPERM; not a directory ENOTSUP; EEXIST when registered).
  The index is in memory only (not written to /private/var/db/Sandbox/containers) and nothing reads it yet.
- the target filter (0x0e) is answered for a call 2 that a process asks about itself (self, its process group, its
  sandbox): siriactionsd's (allow mach-task-name (target self)) now matches. Other target questions stay false.

## Tests

`tests/run.sh` builds and runs the host tests; `tests/sbeval_test.c` builds small profiles by hand in the spec's
format (allow, deny, default, literal, prefix, subpath, variables, repeat-seek, regex through a test callback, base
chain, platform profile, modifiers, invalid nodes, refused headers).
