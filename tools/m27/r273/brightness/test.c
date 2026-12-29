#define _GNU_SOURCE
#include "level.h"
#include <signal.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <sys/stat.h>
static int bad;
#define T(x) do { if (!(x)) { printf("FAILED: %s\n", #x); bad++; } } while (0)
static void put(const char *s) { FILE *f = fopen(path, "w"); fputs(s, f); fclose(f); }
int main(int argc, char **argv) {
    static char p[200], n[210]; struct stat st;
    if (argc != 2) return 2;
    snprintf(p, sizeof p, "%s/level", argv[1]); snprintf(n, sizeof n, "%s.new", p); path = p;
    T(load() == -1);
    save(410); T(load() == 410 && stored == 410);
    save(0); T(load() == 0); save(kTop); T(load() == kTop);
    T(stat(n, &st) != 0);
    const char *odd[] = {"", "\n", "1025\n", "99999\n", "4294967700\n", "-1\n", "41", "41x", "41 \n", "0x20\n", "41\n9\n", " 41\n", "aaaaaaaaaaaaaaaaaaaaaaa"};
    for (unsigned i = 0; i < sizeof odd / sizeof *odd; i++) { put(odd[i]); if (load() != -1) { printf("FAILED: taken: %s\n", odd[i]); bad++; } }
    put("7\n"); T(load() == 7);
    T(symlink("/etc/passwd", n) == 0); save(500); T(load() == 500);                 // a link in the new file's place is not followed
    unlink(p); T(mkfifo(p, 0600) == 0); T(load() == -1); unlink(p); //                         // does not wait
    put("9\n"); T(rename(p, n) == 0); T(symlink(n, p) == 0); T(load() == -1);
    save(300); T(lstat(p, &st) == 0 && S_ISREG(st.st_mode) && load() == 300);
    signal(SIGXFSZ, SIG_IGN); struct rlimit one = {1, RLIM_INFINITY}, all = {RLIM_INFINITY, RLIM_INFINITY};
    setrlimit(RLIMIT_FSIZE, &one); stored = -1; save(200); setrlimit(RLIMIT_FSIZE, &all); T(stored == -1 && load() == 300);   // a full disk
    chmod(argv[1], 0500); stored = -1; save(200); T(stored == -1 && load() == 300); chmod(argv[1], 0700);   // a disk that refuses
    puts(bad ? "level: FAILED" : "level: ok"); return bad != 0;
}
