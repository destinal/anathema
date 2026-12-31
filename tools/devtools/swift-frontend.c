// stands in CommandLineTools/usr/bin as swift-frontend; Apple's program lies beside it as swift-frontend-aot.
// The translated compiler still believes it runs on arm64: without -target it would build arm64 programs. The driver
// works out its default inside its own process and hands it on, so it has to be given to swift and swiftc too, unless the
// first word is a command (swift build), which is another program.
//
// "swift FILE" would run the program inside the compiler, in memory the compiler writes itself. Translated programs may not
// run such memory, so the file is compiled into a temporary folder and started from there.
#include <mach-o/dyld.h>
#include <errno.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>
static int run(char **v) {
    int st = 0; pid_t k = fork();
    if (!k) { signal(SIGINT, SIG_DFL); signal(SIGQUIT, SIG_DFL); execv(v[0], v); perror(v[0]); _exit(127); }
    while (k < 0 || waitpid(k, &st, 0) < 0) if (k < 0 || errno != EINTR) return 127 << 8;
    return st;
}
static int script(char *self, char **v) {
    char d[] = "/tmp/swift.XXXXXX", out[40], src[40], sw[4096], *e = strrchr(self, '/'), *dot = strrchr(v[1], '.');
    if (!mkdtemp(d)) { perror("swift"); return 127; }
    snprintf(out, sizeof out, "%s/main", d); snprintf(src, sizeof src, "%s/main.swift", d);
    snprintf(sw, sizeof sw, "%.*s/swiftc", (int)(e - self), self);
    char full[4096], *file = v[1];
    if (!dot || strcmp(dot, ".swift")) { if (realpath(file, full) && !symlink(full, src)) file = src; }
    char *c[] = {sw, file, "-o", out, 0}; int st = run(c);
    if (!st) {
        signal(SIGINT, SIG_IGN); signal(SIGQUIT, SIG_IGN); /* the program's to answer */
        v[1] = out; st = run(v + 1);
    }
    unlink(out); unlink(src); rmdir(d);
    if (WIFSIGNALED(st)) { signal(WTERMSIG(st), SIG_DFL); raise(WTERMSIG(st)); }
    return WEXITSTATUS(st);
}
int main(int n, char **v) {
    char p[4096], r[4096], *b = strrchr(v[0], '/'); unsigned z = sizeof p; int i, own = 0, at = 0;
    b = b ? b + 1 : v[0];
    if (_NSGetExecutablePath(p, &z) || !realpath(p, r) || strlen(r) + 5 > sizeof r) return 127;
    if (n > 1 && !strcmp(b, "swift") && v[1][0] != '-' && strpbrk(v[1], "./")) return script(r, v);
    strcat(r, "-aot");
    for (i = 1; i < n; i++) own |= !strcmp(v[i], "-target") || !strncmp(v[i], "-target=", 8) || v[i][0] == '@';
    if (n > 1 && !strcmp(v[1], "-frontend")) at = 2;
    else if (n > 1 && (!strcmp(b, "swiftc") || (!strcmp(b, "swift") && v[1][0] == '-'))) at = 1;
    if (at && !own) {
        char **w = malloc((n + 3) * sizeof *w); if (!w) return 127;
        for (i = 0; i < at; i++) w[i] = v[i];
        w[at] = "-target"; w[at + 1] = "x86_64-apple-macosx27.0";
        for (i = at; i <= n; i++) w[i + 2] = v[i];
        v = w;
    }
    execv(r, v); perror(r); return 127;
}
