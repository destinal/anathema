; pointers to thread and threadgroup memory and to functions, kept in arrays in thread memory: two of each, picked by a number
; that only the run knows, so that no pass can take the arrays apart
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx14.0.0"
define internal i32 @one(i32 %x) {
  %r = add i32 %x, 1
  ret i32 %r
}
define internal i32 @two(i32 %x) {
  %r = mul i32 %x, 2
  ret i32 %r
}
define void @thread(ptr addrspace(1) %o, i32 %i) {
  %v = alloca [8 x i32]
  %a = alloca [2 x ptr]
  %w = getelementptr [8 x i32], ptr %v, i32 0, i32 4
  store i32 5, ptr %v
  store i32 6, ptr %w
  %a1 = getelementptr [2 x ptr], ptr %a, i32 0, i32 1
  store ptr %v, ptr %a
  store ptr %w, ptr %a1
  %k = and i32 %i, 1
  %at = getelementptr [2 x ptr], ptr %a, i32 0, i32 %k
  %p = load ptr, ptr %at
  %r = load i32, ptr %p
  store i32 %r, ptr addrspace(1) %o, align 4
  ret void
}
define void @group(ptr addrspace(1) %o, i32 %i, ptr addrspace(3) %t) {
  %a = alloca [2 x ptr addrspace(3)]
  %w = getelementptr i32, ptr addrspace(3) %t, i32 4
  %a1 = getelementptr [2 x ptr addrspace(3)], ptr %a, i32 0, i32 1
  store ptr addrspace(3) %t, ptr %a
  store ptr addrspace(3) %w, ptr %a1
  %k = and i32 %i, 1
  %at = getelementptr [2 x ptr addrspace(3)], ptr %a, i32 0, i32 %k
  %p = load ptr addrspace(3), ptr %at
  store i32 %i, ptr addrspace(3) %p
  %r = load i32, ptr addrspace(3) %p
  store i32 %r, ptr addrspace(1) %o, align 4
  ret void
}
define void @function(ptr addrspace(1) %o, i32 %i) {
  %a = alloca [2 x ptr]
  %a1 = getelementptr [2 x ptr], ptr %a, i32 0, i32 1
  store ptr @one, ptr %a
  store ptr @two, ptr %a1
  %k = and i32 %i, 1
  %at = getelementptr [2 x ptr], ptr %a, i32 0, i32 %k
  %f = load ptr, ptr %at
  %r = call i32 %f(i32 %i)
  store i32 %r, ptr addrspace(1) %o, align 4
  ret void
}
!air.kernel = !{!0, !1, !2}
!air.version = !{!20}
!air.language_version = !{!21}
!0 = !{ptr @thread, !3, !4}
!1 = !{ptr @group, !3, !5}
!2 = !{ptr @function, !3, !4}
!3 = !{}
!4 = !{!6, !7}
!5 = !{!6, !7, !8}
!6 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"o"}
!7 = !{i32 1, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint", !"air.arg_name", !"i"}
!8 = !{i32 2, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read_write", !"air.address_space", i32 3, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"uint", !"air.arg_name", !"t"}
!20 = !{i32 2, i32 6, i32 0}
!21 = !{!"Metal", i32 3, i32 1, i32 0}
