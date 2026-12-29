// The file that keeps the level: nothing of macOS here, test.sh runs it on Linux.
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
enum { kTop = 1024 };
static const char *path = "/var/db/anathema-brightness";
static int stored = -1;
// digits and one line feed, 0..1024; anything else is no level
int parse(const char *s, size_t n) {
    int v = 0; size_t i = 0;
    for (; i < n && i < 5 && s[i] >= '0' && s[i] <= '9'; i++) v = v * 10 + (s[i] - '0');
    return i && i + 1 == n && s[i] == '\n' && v <= kTop ? v : -1;
}
static int load(void) {
    char b[16];
    int f = open(path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK);
    if (f < 0) return -1;
    ssize_t n = read(f, b, sizeof b);
    close(f);
    return n > 0 ? parse(b, (size_t)n) : -1;
}
// a new file in the old one's place: a power cut leaves the one or the other
static void save(int v) {
    char b[16], t[128];
    int n = snprintf(b, sizeof b, "%d\n", v);
    snprintf(t, sizeof t, "%s.new", path);
    unlink(t);
    int f = open(t, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0644);
    if (f < 0) return;
    int good = write(f, b, (size_t)n) == n && fsync(f) == 0;
    close(f);
    if (good && rename(t, path) == 0) stored = v; else unlink(t);
}
