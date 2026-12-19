/* fakelayer: nvkwork's part "layer" on Linux, on a driver built with Mesa's pretend compositor (wsi_iosurface_layer_fake.c, setup-wsi.sh lavapipe).
 *   fakelayer DRIVER layer --out DIR     exit status 3: the compositor saw a surface written while it was in use */
#include "wsi_iosurface_layer_fake.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static struct wsi_iosurface_fake_layer fake = { .width = 128, .height = 96, .refresh_us = 16667, .message_us = 1500 };
int nvkwork_main(int argc, char **argv);
const void *nvkwork_layer(void) { return &fake; }
static void report(void)
{
    const int bad = fake.busy_writes || fake.torn || fake.same || fake.layers;
    printf("compositor: %u commits, %u drawn, %u overtaken; written while in use %u, torn %u, same %u, layers left %u: %s\n", fake.commits, fake.drawn, fake.too_fast, fake.busy_writes, fake.torn, fake.same, fake.layers, bad ? "WRONG" : "ok"); fflush(stdout);
    if (bad) _Exit(3);
}
int main(int argc, char **argv)
{
    for (int k = 3; k + 1 < argc; k++) if (!strcmp(argv[k], "--out")) fake.dump = argv[k + 1];
    atexit(report); return nvkwork_main(argc, argv);
}
