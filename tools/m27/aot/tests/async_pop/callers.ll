target triple = "x86_64-unknown-linux-gnu"
declare void @estub()
define swifttailcc void @native_1(i64 %a) {
 musttail call swifttailcc void @estub(i64 100)
 ret void
}
define swifttailcc void @native_2(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101)
 ret void
}
define swifttailcc void @native_3(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102)
 ret void
}
define swifttailcc void @native_4(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103)
 ret void
}
define swifttailcc void @native_5(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104)
 ret void
}
define swifttailcc void @native_6(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104,i64 105)
 ret void
}
define swifttailcc void @native_7(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104,i64 105,i64 106)
 ret void
}
define swifttailcc void @native_8(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104,i64 105,i64 106,i64 107)
 ret void
}
define swifttailcc void @native_9(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104,i64 105,i64 106,i64 107,i64 108)
 ret void
}
define swifttailcc void @native_10(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104,i64 105,i64 106,i64 107,i64 108,i64 109)
 ret void
}
define swifttailcc void @native_11(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104,i64 105,i64 106,i64 107,i64 108,i64 109,i64 110)
 ret void
}
define swifttailcc void @native_12(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104,i64 105,i64 106,i64 107,i64 108,i64 109,i64 110,i64 111)
 ret void
}
define swifttailcc void @native_13(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104,i64 105,i64 106,i64 107,i64 108,i64 109,i64 110,i64 111,i64 112)
 ret void
}
define swifttailcc void @native_14(i64 %a) {
 musttail call swifttailcc void @estub(i64 100,i64 101,i64 102,i64 103,i64 104,i64 105,i64 106,i64 107,i64 108,i64 109,i64 110,i64 111,i64 112,i64 113)
 ret void
}
