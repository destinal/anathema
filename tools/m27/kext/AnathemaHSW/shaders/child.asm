// Test only: the child of spawn.asm. Counts from 1 to 1000 in dword 16 of buffer 0, with a rest after each step (some 10 ms in all), writes
// 0xd0d0 to dword 17 and ends. SPDX-License-Identifier: MIT
mov(8)          g2<1>UD         0x40UD                          { align1 WE_all 1Q };
mov(8)          g3<1>UD         0UD                             { align1 WE_all 1Q };
mov(1)          g6<1>UD         1000UD                          { align1 WE_all 1N };
add(8)          g3<1>D          g3<8,8,1>D      1D              { align1 WE_all 1Q };
send(8)         null<1>UW       g2<8,8,1>UD     0x04026e00
                            dp data 1 MsgDesc: ( DC untyped surface write, Surface = 0, SIMD8, 1 channel) mlen 2 rlen 0 { align1 WE_all 1Q };
mov(1)          g5<1>UD         1000UD                          { align1 WE_all 1N };
add.nz.f0.0(1)  g5<1>D          g5<0,1,0>D      -1D             { align1 WE_all 1N };
(+f0.0) jmpi(1) -32D                                            { align1 WE_all 1N };
add.nz.f0.0(1)  g6<1>D          g6<0,1,0>D      -1D             { align1 WE_all 1N };
(+f0.0) jmpi(1) -112D                                           { align1 WE_all 1N };
mov(8)          g2<1>UD         0x44UD                          { align1 WE_all 1Q };
mov(8)          g3<1>UD         0xd0d0UD                        { align1 WE_all 1Q };
send(8)         null<1>UW       g2<8,8,1>UD     0x04026e00
                            dp data 1 MsgDesc: ( DC untyped surface write, Surface = 0, SIMD8, 1 channel) mlen 2 rlen 0 { align1 WE_all 1Q };
mov(8)          g127<1>UD       g0<8,8,1>UD                     { align1 WE_all 1Q };
send(8)         null<1>UW       g127<8,8,1>UD   0x82000012
                            thread_spawner MsgDesc: mlen 1 rlen 0           { align1 WE_all 1Q EOT };
