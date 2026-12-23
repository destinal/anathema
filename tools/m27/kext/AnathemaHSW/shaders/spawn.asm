// Test only: a group that asks the thread spawner for a child (interface descriptor 1, nothing but its header as payload) and ends without
// waiting for it. Message: PRM volume 7, "Thread Spawn Message". SPDX-License-Identifier: MIT
mov(8)          g10<1>UD        0UD                             { align1 WE_all 1Q };
mov(1)          g10.2<1>UD      16UD                            { align1 WE_all 1N };
send(8)         null<1>UW       g10<8,8,1>UD    0x02000001
                            thread_spawner MsgDesc: mlen 1 rlen 0           { align1 WE_all 1Q };
mov(8)          g127<1>UD       g0<8,8,1>UD                     { align1 WE_all 1Q };
send(8)         null<1>UW       g127<8,8,1>UD   0x82000010
                            thread_spawner MsgDesc: mlen 1 rlen 0           { align1 WE_all 1Q EOT };
