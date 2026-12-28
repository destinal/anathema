// fulltest CLIENTS MB: programs that share a card until its memory is used up. Each takes up to MB in buffers and pictures and
// holds on to them; when all are there, each works on with what it has and asks for more. A program that is refused memory must
// get nil or a failed command buffer and live: no client may end by a signal, no finished command buffer may be wrong.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <signal.h>
#include <spawn.h>
#include <sys/wait.h>
extern char **environ;

static NSString *const kSource = @"#include <metal_stdlib>\nusing namespace metal;\n"
    "kernel void add(device uint *p [[buffer(0)]], constant uint &k [[buffer(1)]], uint i [[thread_position_in_grid]]) { p[i] = i + k; }";
enum { kSide = 512, kWords = 1 << 18 };

typedef struct { int refused, failed, wrong; } Tally;

static void work(id<MTLDevice> d, id<MTLCommandQueue> q, id<MTLComputePipelineState> add, id<MTLBuffer> b, id<MTLTexture> t, uint32_t k, Tally *out) {
  id<MTLBuffer> back = [d newBufferWithLength:kSide * kSide * 4 options:MTLResourceStorageModeShared];
  if (!back) { out->refused++; return; }
  id<MTLCommandBuffer> c = [q commandBuffer];
  id<MTLComputeCommandEncoder> e = [c computeCommandEncoder];
  [e setComputePipelineState:add];
  [e setBuffer:b offset:0 atIndex:0];
  [e setBytes:&k length:4 atIndex:1];
  [e dispatchThreads:MTLSizeMake(kWords, 1, 1) threadsPerThreadgroup:MTLSizeMake(64, 1, 1)];
  [e endEncoding];
  if (t) {
    MTLRenderPassDescriptor *p = [MTLRenderPassDescriptor renderPassDescriptor];
    p.colorAttachments[0].texture = t;
    p.colorAttachments[0].loadAction = MTLLoadActionClear;
    p.colorAttachments[0].storeAction = MTLStoreActionStore;
    p.colorAttachments[0].clearColor = MTLClearColorMake((k & 1) ? 1 : 0, 0, 1, 1);
    [[c renderCommandEncoderWithDescriptor:p] endEncoding];
    id<MTLBlitCommandEncoder> l = [c blitCommandEncoder];
    [l copyFromTexture:t sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0) sourceSize:MTLSizeMake(kSide, kSide, 1)
              toBuffer:back destinationOffset:0 destinationBytesPerRow:kSide * 4 destinationBytesPerImage:kSide * kSide * 4];
    [l endEncoding];
  }
  [c commit];
  [c waitUntilCompleted];
  if (c.status != MTLCommandBufferStatusCompleted) { out->failed++; return; }
  const uint32_t *w = b.contents, *x = back.contents, want = (k & 1) ? 0xffff00ff : 0xff0000ff;   // RGBA bytes
  int bad = 0;
  for (uint32_t i = 0; i < kWords; i++) bad |= w[i] != i + k;
  if (t) for (uint32_t i = 0; i < kSide * kSide; i++) bad |= (x[i] != want) << 1;
  if (bad) { out->wrong++; fprintf(stderr, "wrong:%s%s, buffer 0x%x 0x%x picture 0x%x\n", bad & 1 ? " buffer" : "", bad & 2 ? " picture" : "", w[0], w[kWords - 1], x[0]); }
}

static int client(int mb) {
  id<MTLDevice> d = MTLCreateSystemDefaultDevice();
  id<MTLCommandQueue> q = [d newCommandQueue];
  NSError *err = nil;
  id<MTLLibrary> lib = [d newLibraryWithSource:kSource options:nil error:&err];
  id<MTLFunction> f = [lib newFunctionWithName:@"add"];
  id<MTLComputePipelineState> add = f ? [d newComputePipelineStateWithFunction:f error:&err] : nil;
  if (!q || !add) { printf("nothing\n"); fflush(stdout); return 0; }   // no device for a program that comes too late is an answer as well
  NSMutableArray *bufs = [NSMutableArray array], *pics = [NSMutableArray array];
  Tally t = {0};
  MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:kSide height:kSide mipmapped:NO];
  td.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
  td.storageMode = MTLStorageModePrivate;
  for (int have = 0; have < mb; have += 2) @autoreleasepool {
    id<MTLBuffer> b = [d newBufferWithLength:kWords * 4 options:MTLResourceStorageModeShared];
    id<MTLTexture> p = [d newTextureWithDescriptor:td];
    if (b) [bufs addObject:b];
    if (p) [pics addObject:p];
    if (!b || !p) { t.refused++; break; }
    if (have % 16 == 0) work(d, q, add, b, p, have + 7, &t);
  }
  printf("holds %d buffers %d pictures\n", (int)bufs.count, (int)pics.count); fflush(stdout);
  char go; (void)!read(0, &go, 1);
  for (uint32_t k = 0; k < 24; k++) @autoreleasepool {
    id<MTLTexture> more = [d newTextureWithDescriptor:td];
    if (!more) t.refused++;
    if (bufs.count) work(d, q, add, bufs[k % bufs.count], more ?: pics.count ? pics[k % pics.count] : nil, k * 1000 + 1, &t);
  }
  printf("refused %d failed %d wrong %d\n", t.refused, t.failed, t.wrong); fflush(stdout);
  return t.wrong ? 3 : 0;
}

int main(int argc, char **argv) {
  @autoreleasepool {
    if (argc == 3 && !strcmp(argv[1], "client")) return client(atoi(argv[2]));
    const int n = argc > 1 ? atoi(argv[1]) : 20;
    char *mb = argc > 2 ? argv[2] : "64";
    if (n < 1 || n > 64) return 2;
    struct { pid_t pid; FILE *out; int in; } c[64];
    int nothing = 0, refused = 0, failed = 0, wrong = 0, died = 0;
    signal(SIGPIPE, SIG_IGN);
    for (int i = 0; i < n; i++) {
      int o[2], in[2];
      if (pipe(o) || pipe(in)) return 2;
      fcntl(o[0], F_SETFD, FD_CLOEXEC); fcntl(in[1], F_SETFD, FD_CLOEXEC);
      posix_spawn_file_actions_t a;
      posix_spawn_file_actions_init(&a);
      posix_spawn_file_actions_adddup2(&a, o[1], 1); posix_spawn_file_actions_adddup2(&a, in[0], 0);
      posix_spawn_file_actions_addclose(&a, o[1]); posix_spawn_file_actions_addclose(&a, in[0]);
      char *args[] = {argv[0], "client", mb, NULL};
      if (posix_spawn(&c[i].pid, argv[0], &a, NULL, args, environ)) return 2;
      close(o[1]); close(in[0]);
      c[i].out = fdopen(o[0], "r"); c[i].in = in[1];
      char line[200] = "died\n";
      if (!fgets(line, sizeof line, c[i].out)) strcpy(line, "died\n");
      printf("client %d: %s", i, line); fflush(stdout);
      nothing += !strcmp(line, "nothing\n");
    }
    for (int i = 0; i < n; i++) (void)!write(c[i].in, "g", 1);
    for (int i = 0; i < n; i++) {
      char line[200]; int st = 0, r, f, w;
      while (fgets(line, sizeof line, c[i].out))
        if (sscanf(line, "refused %d failed %d wrong %d", &r, &f, &w) == 3) refused += r > 0, failed += f, wrong += w;
      waitpid(c[i].pid, &st, 0);
      if (WIFSIGNALED(st)) { died++; printf("client %d: signal %d\n", i, WTERMSIG(st)); }
    }
    printf("%d clients: %d without a device, %d refused memory, %d command buffers failed, %d wrong, %d died\n", n, nothing, refused, failed, wrong, died);
    if (!nothing && !refused && !failed && !died && !wrong) { printf("VOID the card was never full\n"); return 4; }
    printf("%s full\n", died || wrong ? "FAIL" : "PASS");
    return died || wrong;
  }
}
