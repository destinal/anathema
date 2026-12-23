// SPDX-License-Identifier: MIT
// texture binding fixtures (our own source; the AIR made from it is never committed): run by harness/bindtest.sh with
// the bindless arrays and with fixed bindings, which must give the same results
#include <metal_stdlib>
using namespace metal;

constexpr sampler cs(coord::normalized, address::repeat, filter::linear);
constexpr sampler cd(coord::normalized, address::clamp_to_edge, filter::nearest, compare_func::less);

kernel void bd_sample(texture2d<float> a [[texture(0)]], texture2d<float> b [[texture(6)]], sampler s0 [[sampler(0)]], sampler s1 [[sampler(5)]],
                      device float4 *out [[buffer(0)]], uint2 g [[thread_position_in_grid]])
{
    float2 p = (float2(g) + 0.5) / 8.0;
    device float4 *o = out + 4 * (g.y * 8 + g.x);
    o[0] = a.sample(s0, p, level(0));
    o[1] = b.sample(s1, p * 2.0, level(1));
    o[2] = a.sample(cs, p + 0.25, level(0)) + b.read(g, 0);
    o[3] = b.gather(s0, p);
}
kernel void bd_kinds(texture2d_array<float> a [[texture(1)]], texture3d<float> v [[texture(2)]], texturecube<float> c [[texture(3)]], depth2d<float> d [[texture(4)]],
                     texture2d<uint> u [[texture(5)]], sampler s [[sampler(2)]], device float4 *out [[buffer(0)]], uint2 g [[thread_position_in_grid]])
{
    float2 p = (float2(g) + 0.5) / 8.0;
    device float4 *o = out + 5 * (g.y * 8 + g.x);
    o[0] = a.sample(s, p, g.x & 1, level(0));
    o[1] = v.sample(s, float3(p, 0.6), level(0));
    o[2] = c.sample(s, float3(p.x - 0.4, p.y - 0.6, 0.9), level(0));
    o[3] = float4(d.sample_compare(cd, p, 0.5, level(0)), d.read(g), 0, 1);
    o[4] = float4(u.read(g));
}
kernel void bd_query(texture2d<float> a [[texture(0)]], texture2d<float> none [[texture(1)]], texture2d_array<float, access::write> w [[texture(2)]],
                     device uint *out [[buffer(0)]])
{
    out[0] = a.get_width(); out[1] = a.get_height(1); out[2] = a.get_num_mip_levels();
    out[3] = is_null_texture(a); out[4] = is_null_texture(none);
    out[5] = w.get_width(); out[6] = w.get_array_size();
    out[7] = is_null_texture(none) ? 7 : uint(none.read(uint2(1)).x * 255);
}
kernel void bd_write(texture2d<float> a [[texture(0)]], texture2d<float, access::write> w [[texture(9)]], uint2 g [[thread_position_in_grid]])
{
    float4 t = a.read(g);
    w.write(t.wzyx, g);
    if (all(g < 4)) w.write(t * 0.4, g, 1); // 0.4: no texel lands halfway between two 8-bit values
    w.write(t, g, 7); // a level the texture does not have: goes nowhere
}
kernel void bd_rw(texture2d<float> a [[texture(0)]], texture2d<float, access::read_write> w [[texture(1)]], uint2 g [[thread_position_in_grid]])
{
    w.write(w.read(g) * 0.5 + a.read(g).yxwz * 0.5, g);
}
kernel void bd_array(array<texture2d<float>, 4> ts [[texture(2)]], device float4 *out [[buffer(0)]], uint2 g [[thread_position_in_grid]])
{
    out[g.y * 8 + g.x] = ts[0].read(g) + ts[3].read(g.yx);
}
kernel void bd_dynamic(array<texture2d<float>, 4> ts [[texture(2)]], device float4 *out [[buffer(0)]], uint2 g [[thread_position_in_grid]])
{
    out[g.y * 8 + g.x] = ts[(g.x + g.y) & 3].read(g);
}
kernel void bd_pick(texture2d<float> a [[texture(0)]], texture2d<float> b [[texture(1)]], sampler s [[sampler(0)]], constant uint &which [[buffer(1)]],
                    device float4 *out [[buffer(0)]], uint2 g [[thread_position_in_grid]])
{
    texture2d<float> t = (g.x ^ which) & 1 ? a : b;
    out[g.y * 8 + g.x] = t.sample(s, (float2(g) + 0.5) / 8.0, level(0));
}
kernel void bd_buffer(texture_buffer<float> r [[texture(0)]], texture_buffer<float, access::write> w [[texture(1)]], device float4 *out [[buffer(0)]], uint2 g [[thread_position_in_grid]])
{
    uint i = g.y * 8 + g.x;
    float4 t = r.read(i);
    out[i] = t + float(r.get_width());
    w.write(t.yzwx, i);
}

struct BV { float4 pos [[position]]; float2 uv; float4 shade; };
vertex BV bd_vs(uint vid [[vertex_id]], texture2d<float> t [[texture(0)]], sampler s [[sampler(0)]])
{
    float2 p = float2(vid & 1, vid >> 1);
    BV o;
    o.pos = float4(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = float2(p.x, 1.0 - p.y);
    o.shade = t.sample(s, float2(0.3, 0.7), level(0));
    return o;
}
fragment float4 bd_fs(BV in [[stage_in]], texture2d<float> t [[texture(0)]], texture2d<float> m [[texture(3)]], sampler s [[sampler(0)]], sampler n [[sampler(1)]])
{
    return t.sample(s, in.uv) * 0.5 + m.sample(n, in.uv * 2.0) * 0.25 + in.shade * 0.25;
}
