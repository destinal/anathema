#!/usr/bin/env python3
# pick.py: candidates from Khronos' required list (mustpass/main/vk-default): (file, pattern, at most n, evenly spread)
import re,glob,sys
L='src/external/vulkancts/mustpass/main/vk-default/'
want=[('info','info\\.(device_properties|device_mandatory_features|device_memory_properties|memory_limits|device_queue_family_properties)$',9),
('api','api\\.smoke\\.',20),
('api','api\\.copy_and_blit\\.core\\.buffer_to_buffer\\.',8),
('api','api\\.copy_and_blit\\.core\\.image_to_image\\.simple_tests\\.',6),
('api','api\\.copy_and_blit\\.core\\.buffer_to_image\\.',4),('api','api\\.copy_and_blit\\.core\\.image_to_buffer\\.',4),
('api','api\\.copy_and_blit\\.core\\.blit_image\\.simple_tests\\.whole\\.',4),('api','api\\.copy_and_blit\\.core\\.resolve_image\\.whole\\.',3),
('api','api\\.fill_and_update_buffer\\.suballocation\\.',8),('api','api\\.image_clearing\\.core\\.clear_color_image\\.2d\\.optimal\\.single_layer\\.r8g8b8a8_unorm',3),
('api','api\\.buffer_view\\.access\\.suballocation\\.buffer_view_memory_test',3),
('memory','memory\\.allocation\\.basic\\.size_(1MiB|8MiB|64KiB)\\.',6),('memory','memory\\.allocation\\.random\\.',3),('memory','memory\\.mapping\\.suballocation\\.full\\.',4),('memory','memory\\.binding\\.regular\\.',5),('memory','memory\\.pipeline_barrier\\.',6),
('compute','compute\\.pipeline\\.basic\\.(?!read_unbound|replicated)',70),('compute','compute\\.pipeline\\.builtin_var\\.',11),('compute','compute\\.pipeline\\.indirect_dispatch\\.',6),
('compute','compute\\.pipeline\\.zero_initialize_workgroup_memory\\.',4),
('draw','draw\\.renderpass\\.simple_draw\\.',4),('draw','draw\\.renderpass\\.indexed_draw\\.',4),('draw','draw\\.renderpass\\.instanced\\.',4),('draw','draw\\.renderpass\\.basic_draw\\.draw\\.',4),('draw','draw\\.dynamic_rendering\\.primary_cmd_buff\\.simple_draw\\.',4),('draw','draw\\.renderpass\\.scissor\\.',4),
('image/*','image\\.store\\.with_format\\.(2d|3d)\\.r8g8b8a8_unorm$|image\\.load_store\\.with_format\\.(1d|2d|3d|cube)\\.(r32_uint|r8g8b8a8_unorm|r32g32b32a32_sfloat)$|image\\.atomic_operations\\.add\\.2d\\.r32ui',12),('image/*','image\\.image_size\\.2d\\.',3),
('sparse-resources','sparse_resources\\.buffer\\.(ssbo|transfer)\\.',14),('sparse-resources','sparse_resources\\.image_sparse_binding\\.2d\\.(r8g8b8a8_unorm|r32_uint)',4),('sparse-resources','sparse_resources\\.image_sparse_residency\\.2d\\.(r8g8b8a8_unorm|r32_uint)',4),('sparse-resources','sparse_resources\\.mipmap_sparse_residency\\.2d\\.r8g8b8a8_unorm',2),
('synchronization','synchronization\\.basic\\.',29),('synchronization','synchronization\\.smoke\\.(fences|binary_semaphores|timeline_semaphores)',4),('synchronization','synchronization\\.op\\.single_queue\\.(fence|barrier|timeline_semaphore)\\.write_(copy_buffer|ssbo_compute)_read_(copy_buffer|ssbo_compute)\\.',9),
('synchronization2','synchronization2\\.basic\\.',26),
('query-pool','query_pool\\.occlusion_query\\.basic',2),('query-pool','query_pool\\.statistics_query\\.(compute_shader_invocations|vertex_shader_invocations)',8)]
seen=[]
for f,p,n in want:
    l=[x.strip() for g in sorted(glob.glob(L+f+'.txt')) for x in open(g)]; m=[x for x in l if re.match('dEQP-VK\\.(?:%s)'%p,x)]
    if not m: print('nothing for',p,file=sys.stderr)
    s=m if len(m)<=n else [m[i*(len(m)-1)//(n-1)] for i in range(n)]
    seen+=[x for x in s if x not in seen]
print('\n'.join(seen))
