// The on-screen windows as pid, owner, layer, title, size (tab separated). CoreGraphics' window list needs no
// accessibility permission; titles stay empty without screen recording permission, which is fine here.
// Layer 0 is an ordinary window, 25 a menu bar status item.
ObjC.import('CoreGraphics'); ObjC.import('Foundation');
function run(argv) {
  var a = ObjC.castRefToObject($.CGWindowListCopyWindowInfo(1 | 16, 0));  // on screen, without the desktop
  var out = [];
  for (var i = 0; i < a.count; i++) {
    var w = a.objectAtIndex(i);
    var g = function(k) { var v = w.objectForKey(k); return v.isNil() ? null : ObjC.unwrap(v); };
    var b = w.objectForKey('kCGWindowBounds');
    out.push([g('kCGWindowOwnerPID'), g('kCGWindowOwnerName'), g('kCGWindowLayer'), g('kCGWindowName') || '',
      Math.round(ObjC.unwrap(b.objectForKey('Width'))) + 'x' + Math.round(ObjC.unwrap(b.objectForKey('Height')))].join('\t'));
  }
  return out.join('\n');
}
