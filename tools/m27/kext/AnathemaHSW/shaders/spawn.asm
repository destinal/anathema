// Test only: a thread that asks the thread spawner for a child (interface descriptor 1) and ends without waiting for it. Message: PRM volume 7,
// "Thread Spawn Message". g1 constants: dword 1: dword 4 of the message (length and place of the child's payload in the URB), dword 2: which
// bits of the message's first dword (URB handle) come from the thread's own header. How it ends is for the caller to patch: with a URB
// handle (media pipeline) or without. First it writes its header and constants to buffer 0 at 0x80, to show that it runs. SPDX-License-Identifier: MIT
mov(8)          g2<1>UW         0x76543210V                     { align1 WE_all 1Q };
mov(8)          g4<1>UD         g2<8,8,1>UW                     { align1 WE_all 1Q };
shl(8)          g4<1>UD         g4<8,8,1>UD     2UD             { align1 WE_all 1Q };
add(8)          g4<1>UD         g4<8,8,1>UD     0x80UD          { align1 WE_all 1Q };
mov(8)          g5<1>UD         g0<8,8,1>UD                     { align1 WE_all 1Q };
send(8)         null<1>UW       g4<8,8,1>UD     0x04026e00
                            dp data 1 MsgDesc: ( DC untyped surface write, Surface = 0, SIMD8, 1 channel) mlen 2 rlen 0 { align1 WE_all 1Q };
add(8)          g6<1>UD         g4<8,8,1>UD     0x20UD          { align1 WE_all 1Q };
mov(8)          g7<1>UD         g1<8,8,1>UD                     { align1 WE_all 1Q };
send(8)         null<1>UW       g6<8,8,1>UD     0x04026e00
                            dp data 1 MsgDesc: ( DC untyped surface write, Surface = 0, SIMD8, 1 channel) mlen 2 rlen 0 { align1 WE_all 1Q };
mov(8)          g10<1>UD        0UD                             { align1 WE_all 1Q };
and(1)          g10<1>UD        g0<0,1,0>UD     g1.2<0,1,0>UD   { align1 WE_all 1N };
mov(1)          g10.2<1>UD      16UD                            { align1 WE_all 1N };
mov(1)          g10.4<1>UD      g1.1<0,1,0>UD                   { align1 WE_all 1N };
send(8)         null<1>UW       g10<8,8,1>UD    0x02000001
                            thread_spawner MsgDesc: mlen 1 rlen 0           { align1 WE_all 1Q };
mov(8)          g127<1>UD       g0<8,8,1>UD                     { align1 WE_all 1Q };
send(8)         null<1>UW       g127<8,8,1>UD   0x82000010
                            thread_spawner MsgDesc: mlen 1 rlen 0           { align1 WE_all 1Q EOT };
