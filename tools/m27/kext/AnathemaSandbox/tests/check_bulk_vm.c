// cb: black-box test of __mac_syscall("Sandbox", 21), sandbox_check_bulk's kernel call. Raw call, so the
// same source shows what genuine 27.3 answers and what our kext answers.
// Genuine 27.3: 0 allowed, 1 refused, 2 no such file id, 22 no such volume. Build: cc -O1 -o cb check_bulk_vm.c
// cb check PID OP FILE...   one line per file: reply byte (preset 0xee; "ee" = not written)
// cb self FILE              the fixed cases on this process and on one that has gone
#include <errno.h>
#include <libproc.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
extern int __mac_syscall(const char *policy, int call, void *arg);
struct req { uint64_t pid, uid, op, flags, count, items, reply; };
struct item { uint64_t oid; int32_t fsid[2]; };
struct uniq { uint8_t uuid[16]; uint64_t uid, puid; int32_t ver, over; uint64_t r2, r3; };  // PROC_PIDUNIQIDENTIFIERINFO
// The second word is the pid version: genuine 27.3 answers ESRCH to the unique id. CB_UID=1: the unique id.
static uint64_t uniqueid(int pid) {
  struct uniq u = {0};
  return proc_pidinfo(pid, 17, 1, &u, sizeof u) > 0 ? (getenv("CB_UID") ? u.uid : (uint32_t)u.ver) : 0;
}
static int item_of(const char *p, struct item *it) {
  struct stat s; struct statfs f;
  if (stat(p, &s) || statfs(p, &f)) return perror(p), -1;
  it->oid = s.st_ino; memcpy(it->fsid, &f.f_fsid, 8);
  return 0;
}
static int call(const char *what, struct req r, uint8_t *b, int show) {
  struct timespec a, z;
  memset(b, 0xee, show);
  errno = 0; clock_gettime(CLOCK_MONOTONIC_RAW, &a);
  int rc = __mac_syscall("Sandbox", 21, &r), e = errno;
  clock_gettime(CLOCK_MONOTONIC_RAW, &z);
  printf("%-34s rc %d errno %d reply", what, rc, rc ? e : 0);
  for (int i = 0; i < show; i++) printf(" %02x", b[i]);
  if (getenv("CB_TIME")) printf(" (%ld us)", ((z.tv_sec - a.tv_sec) * 1000000000L + z.tv_nsec - a.tv_nsec) / 1000);
  puts("");
  return rc;
}
int main(int c, char **v) {
  static struct item it[64]; static uint8_t b[64]; int n = 0;
  setvbuf(stdout, NULL, _IOLBF, 0);
  if (c > 4 && !strcmp(v[1], "check")) {
    int pid = atoi(v[2]);
    for (int i = 4; i < c && n < 64; i++) if (!item_of(v[i], &it[n])) n++;
    struct req r = {pid, uniqueid(pid), (uint64_t)v[3], 0, n, (uint64_t)it, (uint64_t)b};
    if (!r.uid) printf("no pid version for pid %d: ", pid);
    return call(v[3], r, b, n) != 0;
  }
  if (c != 3 || strcmp(v[1], "self") || item_of(v[2], &it[0])) return 2;
  it[1] = it[0]; it[1].oid = 0x7fffffffff11ull; it[2] = it[0]; it[3] = it[0]; it[3].fsid[0] = 0x7777;
  char *op = "file-read-data";
  struct req g = {getpid(), uniqueid(getpid()), (uint64_t)op, 0, 4, (uint64_t)it, (uint64_t)b}, r;
  call("good, no such id, good, no such fs", g, b, 4);
  r = g; r.uid++; call("wrong pid version", r, b, 4);
  r = g; r.count = 0; call("count 0", r, b, 4);
  r = g; r.op = 0; call("op NULL", r, b, 4);
  r = g; r.items = 0; call("items NULL", r, b, 4);
  r = g; r.reply = 0; call("reply NULL", r, b, 4);
  r = g; r.count = 1ull << 60; call("count 2^60", r, b, 4);
  r = g; r.count = 1ull << 40; call("count 2^40", r, b, 4);
  r = g; r.op = (uint64_t)"no-such-operation"; call("unknown operation", r, b, 4);
  r = g; r.op = (uint64_t)"forbidden-exec"; call("forbidden-", r, b, 4);
  r = g; r.op = 8; call("op unreadable", r, b, 4);
  r = g; r.items = 8; call("items unreadable", r, b, 4);
  r = g; r.reply = 8; call("reply unwritable", r, b, 4);
  r = g; r.count = 1; call("count 1 of 4", r, b, 4);
  int p[2]; char x; pipe(p);
  pid_t k = fork(); if (!k) { read(p[0], &x, 1); _exit(0); }
  r = g; r.pid = k; r.uid = uniqueid(k); call("live child", r, b, 4); r.uid = 0; call("live child, version 0", r, b, 4); r.uid = uniqueid(k);
  write(p[1], "x", 1); waitpid(k, NULL, 0); call("the child, gone", r, b, 4);
  return 0;
}
