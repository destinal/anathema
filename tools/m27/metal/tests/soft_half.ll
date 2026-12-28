; half on a device without 16-bit floats (soft_half.py has the inputs and the expected results)
target datalayout = "e-p:64:64:64-i1:8:8-i8:8:8-i16:16:16-i32:32:32-i64:64:64-f32:32:32-f64:64:64-v16:16:16-v24:32:32-v32:32:32-v48:64:64-v64:64:64-v96:128:128-v128:128:128-v192:256:256-v256:256:256-v512:512:512-v1024:1024:1024-n8:16:32"
target triple = "air64-apple-macosx14.0.0"
define void @soft_half(ptr addrspace(1) %in, ptr addrspace(1) %out, i32 %i) {
entry:
  %wi = zext i32 %i to i64
  %p = getelementptr inbounds float, ptr addrspace(1) %in, i64 %wi
  %x = load float, ptr addrspace(1) %p, align 4
  %i1 = add nuw nsw i64 %wi, 1
  %p1 = getelementptr inbounds float, ptr addrspace(1) %in, i64 %i1
  %y = load float, ptr addrspace(1) %p1, align 4
  %o = getelementptr inbounds [16 x half], ptr addrspace(1) %out, i64 %wi
  %h = fptrunc float %x to half ; 0: a conversion
  store half %h, ptr addrspace(1) %o, align 2
  %f = fpext half %h to float ; 1: used as a float before it is stored
  %f2 = fmul float %f, 1024.0
  %h2 = fptrunc float %f2 to half
  %o1 = getelementptr inbounds half, ptr addrspace(1) %o, i64 1
  store half %h2, ptr addrspace(1) %o1, align 2
  %k = fptrunc float %y to half ; 2: a sum of halves
  %s = fadd half %h, %k
  %o2 = getelementptr inbounds half, ptr addrspace(1) %o, i64 2
  store half %s, ptr addrspace(1) %o2, align 2
  %v0 = insertelement <2 x float> undef, float %x, i32 0
  %v1 = insertelement <2 x float> %v0, float %y, i32 1
  %vh = fptrunc <2 x float> %v1 to <2 x half> ; 3, 4: two at once
  %va = extractelement <2 x half> %vh, i32 0
  %vb = extractelement <2 x half> %vh, i32 1
  %o3 = getelementptr inbounds half, ptr addrspace(1) %o, i64 3
  store half %va, ptr addrspace(1) %o3, align 2
  %o4 = getelementptr inbounds half, ptr addrspace(1) %o, i64 4
  store half %vb, ptr addrspace(1) %o4, align 2
  %w0 = shufflevector <2 x float> %v1, <2 x float> undef, <3 x i32> <i32 1, i32 0, i32 1>
  %wh = fptrunc <3 x float> %w0 to <3 x half> ; 5 to 7: three
  %wa = extractelement <3 x half> %wh, i32 0
  %wb = extractelement <3 x half> %wh, i32 1
  %wc = extractelement <3 x half> %wh, i32 2
  %o5 = getelementptr inbounds half, ptr addrspace(1) %o, i64 5
  store half %wa, ptr addrspace(1) %o5, align 2
  %o6 = getelementptr inbounds half, ptr addrspace(1) %o, i64 6
  store half %wb, ptr addrspace(1) %o6, align 2
  %o7 = getelementptr inbounds half, ptr addrspace(1) %o, i64 7
  store half %wc, ptr addrspace(1) %o7, align 2
  %u0 = shufflevector <2 x float> %v1, <2 x float> undef, <4 x i32> <i32 1, i32 0, i32 0, i32 1>
  %uh = fptrunc <4 x float> %u0 to <4 x half> ; 8 to 11: four
  %o8 = getelementptr inbounds half, ptr addrspace(1) %o, i64 8
  store <4 x half> %uh, ptr addrspace(1) %o8, align 8
  %m = fmul half %h, %k ; 12: a product
  %o12 = getelementptr inbounds half, ptr addrspace(1) %o, i64 12
  store half %m, ptr addrspace(1) %o12, align 2
  %d = fsub half %h, %k ; 13: a difference
  %o13 = getelementptr inbounds half, ptr addrspace(1) %o, i64 13
  store half %d, ptr addrspace(1) %o13, align 2
  %q = fmul half %h, 0xH1400 ; 14: with 2^-10: the subnormal range and its ties
  %o14 = getelementptr inbounds half, ptr addrspace(1) %o, i64 14
  store half %q, ptr addrspace(1) %o14, align 2
  %n = sub i32 %i, 100 ; 15: an integer
  %c = sitofp i32 %n to half
  %o15 = getelementptr inbounds half, ptr addrspace(1) %o, i64 15
  store half %c, ptr addrspace(1) %o15, align 2
  ret void
}
!air.kernel = !{!0}
!air.version = !{!6}
!air.language_version = !{!7}
!0 = !{ptr @soft_half, !1, !2}
!1 = !{}
!2 = !{!3, !4, !5}
!3 = !{i32 0, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", !"air.address_space", i32 1, !"air.arg_type_size", i32 4, !"air.arg_type_align_size", i32 4, !"air.arg_type_name", !"float", !"air.arg_name", !"in"}
!4 = !{i32 1, !"air.buffer", !"air.location_index", i32 1, i32 1, !"air.read_write", !"air.address_space", i32 1, !"air.arg_type_size", i32 2, !"air.arg_type_align_size", i32 2, !"air.arg_type_name", !"half", !"air.arg_name", !"out"}
!5 = !{i32 2, !"air.thread_position_in_grid", !"air.arg_type_name", !"uint", !"air.arg_name", !"i"}
!6 = !{i32 2, i32 6, i32 0}
!7 = !{!"Metal", i32 3, i32 1, i32 0}
