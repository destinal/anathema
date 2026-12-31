/* Two translated images in one process: argv[1] is loaded first, argv[2] (a copy) later, as a macro plug-in is by
 * swift-frontend. The kernel calls the later one's handler for entries of both. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
typedef void (*hook_t)(unsigned, pthread_t, void *, size_t);
hook_t pthread_introspection_hook_install(hook_t h) { return 0; }
int pthread_main_np(void) { return 0; }
int main(int argc, char **argv) {
    for (int i = 1; i < 3; i++) {
        void *h = dlopen(argv[i], RTLD_LAZY);
        if (!h) return printf("%s\n", dlerror()), 2;
        argv[i] = dlsym(h, "trap");
    }
    struct sigaction sa;
    sigaction(SIGILL, 0, &sa);
    for (int i = 2; i > 0; i--) {
        printf("entry of image %d: ", i), fflush(stdout);
        for (int n = 0; n < 3; n++)
            if (!((int (*)(void *))argv[i])(sa.sa_sigaction)) return printf("lost\n"), 1;
        printf("ok\n");
    }
    return 0;
}
