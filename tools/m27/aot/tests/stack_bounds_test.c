// The stack bounds pthread reports for the calling thread must contain the stack the code runs on. Translated code
// runs on m27aot's arm stack, not the pthread stack: Go's cgo runtime checks this ("runtime/cgo: bad stack bounds"),
// Rust derives its guard page from it. Checked on the main thread, a thread this program creates, and a thread that
// native code (libdispatch) created and calls into this program on.
#include <dispatch/dispatch.h>
#include <pthread.h>
#include <stdio.h>
#include <string.h>

// sp inside [top - size, top), and the 64 KB below sp usable
__attribute__((noinline)) static void check(const char *who) {
  volatile char here[64 * 1024];
  memset((char *)here, 1, sizeof here);
  pthread_t self = pthread_self();
  char *top = pthread_get_stackaddr_np(self);
  size_t size = pthread_get_stacksize_np(self);
  char *sp = (char *)&here[0];
  int inside = sp < top && sp >= top - size && (char *)&here[sizeof here - 1] < top;
  printf("%s: sp %s the reported stack, size %s\n", who, inside ? "inside" : "OUTSIDE", size >= 256 * 1024 ? "ok" : "TOO SMALL");
}

// what Go's x_cgo_getstackbound does, and its check that lo < hi when hi is an address on the stack
__attribute__((noinline)) static void go_check(void) {
  char local;
  pthread_t p = pthread_self();
  char *addr = pthread_get_stackaddr_np(p);
  size_t size = pthread_get_stacksize_np(p);
  char *lo = addr - size;
  printf("go's check: %s\n", lo < &local && &local < addr ? "ok" : "bad stack bounds");
}

static void *thread(void *arg) {
  (void)arg;
  check("pthread_create thread");
  go_check();
  return NULL;
}

int main(void) {
  check("main thread");
  go_check();
  pthread_t t;
  pthread_attr_t a;
  pthread_attr_init(&a);
  pthread_attr_setstacksize(&a, pthread_get_stacksize_np(pthread_self()));  // as Go's _cgo_sys_thread_start does
  pthread_create(&t, &a, thread, NULL);
  pthread_join(t, NULL);
  dispatch_semaphore_t done = dispatch_semaphore_create(0);
  dispatch_async(dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), ^{
    check("dispatch worker thread");
    dispatch_semaphore_signal(done);
  });
  dispatch_semaphore_wait(done, DISPATCH_TIME_FOREVER);
  return 0;
}
