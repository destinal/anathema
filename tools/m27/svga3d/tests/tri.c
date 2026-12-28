/* SPDX-License-Identifier: MIT. A triangle straight through the svga gallium driver, no Vulkan: the first recording for the model. */
#include <stdio.h>
#include <string.h>
#include "pipe/p_context.h"
#include "pipe/p_screen.h"
#include "pipe/p_state.h"
#include "util/u_inlines.h"
#include "util/u_simple_shaders.h"
#include "util/u_draw.h"
#include "cso_cache/cso_context.h"
#include "svga_public.h"
#include "svga_drm_public.h"
#include "tgsi/tgsi_text.h"
#include "nir/tgsi_to_nir.h"
#include "anasvga.h"
#define W 64
#define CHECK(x) do { if (!(x)) { printf("FAIL %s\n", #x); return 1; } } while (0)
static void *sh(struct pipe_context *p, const char *t, int fs)
{
   struct tgsi_token tok[512]; struct pipe_shader_state s = { 0 };
   if (!tgsi_text_translate(t, tok, 512)) return NULL;
   pipe_shader_state_from_tgsi(&s, tok);
   return fs ? p->create_fs_state(p, &s) : p->create_vs_state(p, &s);
}
int main(void)
{
   int fd = anasvga_open(); CHECK(fd >= 0);
   struct svga_winsys_screen *ws = svga_drm_winsys_screen_create(fd); CHECK(ws);
   struct pipe_screen *s = svga_screen_create(ws); CHECK(s);
   struct pipe_context *p = s->context_create(s, NULL, 0); CHECK(p);
   printf("card: %s\n", s->get_name(s));
   struct pipe_resource t = { .target = PIPE_TEXTURE_2D, .format = PIPE_FORMAT_R8G8B8A8_UNORM, .width0 = W, .height0 = W, .depth0 = 1, .array_size = 1,
      .bind = PIPE_BIND_RENDER_TARGET | PIPE_BIND_SAMPLER_VIEW };
   struct pipe_resource *rt = s->resource_create(s, &t); CHECK(rt);
   struct cso_context *cso = cso_create_context(p, 0);
   struct pipe_framebuffer_state fb = { .width = W, .height = W, .nr_cbufs = 1 };
   fb.cbufs[0].texture = rt; fb.cbufs[0].format = t.format;
   cso_set_framebuffer(cso, &fb);
   struct pipe_blend_state bl = { .rt[0].colormask = 15 }; cso_set_blend(cso, &bl);
   struct pipe_depth_stencil_alpha_state ds = { 0 }; cso_set_depth_stencil_alpha(cso, &ds);
   struct pipe_rasterizer_state rs = { .cull_face = PIPE_FACE_NONE, .half_pixel_center = 1, .bottom_edge_rule = 0, .depth_clip_near = 1, .depth_clip_far = 1 };
   cso_set_rasterizer(cso, &rs);
   struct pipe_viewport_state vp = { .scale = { W / 2, W / 2, 0.5f }, .translate = { W / 2, W / 2, 0.5f } }; cso_set_viewport(cso, &vp);
   cso_set_sample_mask(cso, ~0u);
   void *vs = sh(p, "VERT\nDCL IN[0]\nDCL IN[1]\nDCL OUT[0], POSITION\nDCL OUT[1], GENERIC[0]\nMOV OUT[0], IN[0]\nMOV OUT[1], IN[1]\nEND\n", 0); CHECK(vs);
   void *fs = sh(p, "FRAG\nDCL IN[0], GENERIC[0], PERSPECTIVE\nDCL OUT[0], COLOR\nMOV OUT[0], IN[0]\nEND\n", 1); CHECK(fs);
   cso_set_vertex_shader_handle(cso, vs); cso_set_fragment_shader_handle(cso, fs);
   static float v[3][2][4] = { { { -0.8f, -0.8f, 0, 1 }, { 1, 0, 0, 1 } }, { { 0.8f, -0.8f, 0, 1 }, { 0, 1, 0, 1 } }, { { 0, 0.8f, 0, 1 }, { 0, 0, 1, 1 } } };
   struct cso_velems_state ve = { .count = 2 };
   for (int i = 0; i < 2; i++) ve.velems[i] = (struct pipe_vertex_element){ .src_offset = 16 * i, .src_stride = 32, .src_format = PIPE_FORMAT_R32G32B32A32_FLOAT };
   cso_set_vertex_elements(cso, &ve);
   struct pipe_resource *vb = pipe_buffer_create_with_data(p, PIPE_BIND_VERTEX_BUFFER, PIPE_USAGE_DEFAULT, sizeof(v), v); CHECK(vb);
   struct pipe_vertex_buffer b = { .buffer.resource = vb }; cso_set_vertex_buffers(cso, 1, &b);
   union pipe_color_union c = { .f = { 0.25f, 0.25f, 0.25f, 1 } };
   p->clear(p, PIPE_CLEAR_COLOR0, 15, 0, NULL, &c, 0, 0);
   cso_draw_arrays(cso, MESA_PRIM_TRIANGLES, 0, 3);
   struct pipe_transfer *x; struct pipe_box box = { .width = W, .height = W, .depth = 1 };
   unsigned char *m = p->texture_map(p, rt, 0, PIPE_MAP_READ, &box, &x); CHECK(m);
   unsigned char *mid = m + x->stride * (W / 2) + 4 * (W / 2);
   printf("corner %d %d %d, middle %d %d %d (all 0 without a model)\n", m[0], m[1], m[2], mid[0], mid[1], mid[2]);
   p->texture_unmap(p, x);
   puts("done");
   fflush(stdout);
   return 0;
}
