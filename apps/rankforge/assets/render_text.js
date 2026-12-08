// render_text.js — CoreText-based text-to-PNG renderer (JXA).
//
// The Homebrew ffmpeg on this machine is built without drawtext/libass, so
// rankforge renders every text overlay to a transparent PNG here and
// composites with ffmpeg's `overlay` filter instead.
//
// Uses only NSString drawing APIs (attributed-string initializers don't
// bridge in this JXA runtime); multi-color runs and \n lines are laid out
// manually.
//
// usage: osascript -l JavaScript render_text.js <out.png> <fontSize>
//        <strokeWidth> <padding> '<runsJSON>' [lineSpacing]
// runsJSON: [["text","RRGGBB"], ...]  — "\n" inside text starts a new line.
// lineSpacing: line-height multiplier (default 1.35).
// stdout: "<pixelWidth> <pixelHeight>"

ObjC.import('Cocoa');

function hexColor(hex) {
  var r = parseInt(hex.substr(0, 2), 16) / 255;
  var g = parseInt(hex.substr(2, 2), 16) / 255;
  var b = parseInt(hex.substr(4, 2), 16) / 255;
  return $.NSColor.colorWithSRGBRedGreenBlueAlpha(r, g, b, 1);
}

function pickFont(size) {
  // Wide heavy sans (reference channel look), not condensed Impact.
  var names = ['AvenirNext-Heavy', 'Futura-CondensedExtraBold',
               'HelveticaNeue-Black', 'Arial-Black', 'Impact',
               'Arial-BoldMT'];
  for (var i = 0; i < names.length; i++) {
    var font = $.NSFont.fontWithNameSize(names[i], size);
    if (!font.isNil()) return font;
  }
  return $.NSFont.boldSystemFontOfSize(size);
}

function attrsFor(font, colorHex, strokeW) {
  var attrs = $.NSMutableDictionary.alloc.init;
  attrs.setObjectForKey(font, $.NSFontAttributeName);
  attrs.setObjectForKey(hexColor(colorHex), $.NSForegroundColorAttributeName);
  if (strokeW > 0) {
    attrs.setObjectForKey($.NSColor.blackColor, $.NSStrokeColorAttributeName);
    // negative width = stroke AND fill
    attrs.setObjectForKey($.NSNumber.numberWithDouble(-strokeW),
                          $.NSStrokeWidthAttributeName);
  }
  return attrs;
}

function run(argv) {
  var out = argv[0];
  var size = parseFloat(argv[1]);
  var strokeW = parseFloat(argv[2]);
  var pad = parseFloat(argv[3]);
  var runs = JSON.parse(argv[4]);
  var spacing = argv.length > 5 ? parseFloat(argv[5]) : 1.35;

  var font = pickFont(size);

  // Layout: lines of pieces, each piece measured with sizeWithAttributes.
  var lines = [[]];
  for (var i = 0; i < runs.length; i++) {
    var segments = String(runs[i][0]).split('\n');
    for (var s = 0; s < segments.length; s++) {
      if (s > 0) lines.push([]);
      if (segments[s].length === 0) continue;
      var attrs = attrsFor(font, runs[i][1], strokeW);
      var nsText = $(segments[s]);
      var measured = nsText.sizeWithAttributes(attrs);
      lines[lines.length - 1].push({
        text: nsText, attrs: attrs,
        w: Math.ceil(measured.width), h: Math.ceil(measured.height),
      });
    }
  }

  var lineH = Math.ceil(size * spacing);
  var maxW = 1;
  for (var li = 0; li < lines.length; li++) {
    var lw = 0;
    for (var pi = 0; pi < lines[li].length; pi++) lw += lines[li][pi].w;
    if (lw > maxW) maxW = lw;
  }
  var w = maxW + pad * 2;
  var h = lines.length * lineH + pad * 2;

  var rep = $.NSBitmapImageRep.alloc
    .initWithBitmapDataPlanesPixelsWidePixelsHighBitsPerSampleSamplesPerPixelHasAlphaIsPlanarColorSpaceNameBytesPerRowBitsPerPixel(
      null, w, h, 8, 4, true, false, $.NSCalibratedRGBColorSpace, 0, 0);
  var ctx = $.NSGraphicsContext.graphicsContextWithBitmapImageRep(rep);
  $.NSGraphicsContext.saveGraphicsState;
  $.NSGraphicsContext.setCurrentContext(ctx);
  // Unflipped context: y runs bottom-up; draw line 0 at the top.
  for (var li2 = 0; li2 < lines.length; li2++) {
    var x = pad;
    var y = pad + (lines.length - 1 - li2) * lineH;
    for (var pi2 = 0; pi2 < lines[li2].length; pi2++) {
      var piece = lines[li2][pi2];
      piece.text.drawAtPointWithAttributes($.NSMakePoint(x, y), piece.attrs);
      x += piece.w;
    }
  }
  $.NSGraphicsContext.restoreGraphicsState;

  var png = rep.representationUsingTypeProperties(4 /* PNG */, $.NSDictionary.dictionary);
  png.writeToFileAtomically($(out), true);
  return w + ' ' + h;
}
