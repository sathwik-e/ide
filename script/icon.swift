import AppKit
let size: CGFloat = 1024
let img = NSImage(size: NSSize(width: size, height: size))
img.lockFocus()
let ctx = NSGraphicsContext.current!.cgContext
let cs = CGColorSpaceCreateDeviceRGB()
func col(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1) -> CGColor { NSColor(srgbRed: r, green: g, blue: b, alpha: a).cgColor }
func grad(_ cols: [CGColor], _ locs: [CGFloat]) -> CGGradient { CGGradient(colorsSpace: cs, colors: cols as CFArray, locations: locs)! }

// Tile
let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
let tilePath = CGPath(roundedRect: tile, cornerWidth: 185, cornerHeight: 185, transform: nil)
ctx.saveGState(); ctx.setShadow(offset: CGSize(width: 0, height: -14), blur: 36, color: col(0,0,0,0.38)); ctx.addPath(tilePath); ctx.setFillColor(col(0,0,0)); ctx.fillPath(); ctx.restoreGState()
ctx.saveGState(); ctx.addPath(tilePath); ctx.clip()
ctx.drawLinearGradient(grad([col(0.09,0.10,0.20), col(0.03,0.035,0.08)], [0,1]), start: CGPoint(x: 512, y: 924), end: CGPoint(x: 512, y: 100), options: [])
// faint stars
srand48(42)
for _ in 0..<45 { let x = 110 + CGFloat(drand48()) * 800, y = 110 + CGFloat(drand48()) * 800, r = CGFloat(drand48()) * 1.6 + 0.6
  ctx.setFillColor(col(1,1,1, CGFloat(drand48()) * 0.35 + 0.08)); ctx.fillEllipse(in: CGRect(x: x, y: y, width: r, height: r)) }

let c = CGPoint(x: 500, y: 520)
// Glass orb: soft cyan glow + body
ctx.drawRadialGradient(grad([col(0.33,0.75,0.95,0.30), col(0.33,0.75,0.95,0.0)], [0,1]), startCenter: c, startRadius: 150, endCenter: c, endRadius: 360, options: [])
let orbR: CGFloat = 250
ctx.saveGState(); ctx.addEllipse(in: CGRect(x: c.x-orbR, y: c.y-orbR, width: 2*orbR, height: 2*orbR)); ctx.clip()
ctx.drawRadialGradient(grad([col(0.20,0.55,0.80,0.55), col(0.08,0.18,0.38,0.85), col(0.04,0.06,0.14,0.95)], [0,0.55,1]), startCenter: CGPoint(x: c.x-60, y: c.y+70), startRadius: 10, endCenter: c, endRadius: orbR, options: [.drawsAfterEndLocation])
// warm halo around the hole
ctx.drawRadialGradient(grad([col(1.0,0.70,0.40,0.45), col(1.0,0.55,0.30,0.0)], [0,1]), startCenter: c, startRadius: 96, endCenter: c, endRadius: 200, options: [])
// accretion disk: thin, glowing (layered strokes fake a bloom)
let rx: CGFloat = 215, ry: CGFloat = 40
func disk(front: Bool) {
  for (w, a) in [(CGFloat(52), CGFloat(0.12)), (30, 0.26), (16, 0.6), (8, 1.0)] {
    ctx.saveGState()
    ctx.addRect(front ? CGRect(x: 0, y: 0, width: 1024, height: c.y) : CGRect(x: 0, y: c.y, width: 1024, height: 1024)); ctx.clip()
    ctx.setLineWidth(w)
    ctx.addEllipse(in: CGRect(x: c.x-rx, y: c.y-ry, width: 2*rx, height: 2*ry)); ctx.replacePathWithStrokedPath(); ctx.clip()
    ctx.drawLinearGradient(grad([col(1.0,0.50,0.22,a), col(1.0,0.93,0.78,a), col(1.0,0.62,0.30,a)], [0,0.5,1]), start: CGPoint(x: c.x-rx, y: c.y), end: CGPoint(x: c.x+rx, y: c.y), options: [])
    ctx.restoreGState()
  }
}
disk(front: false)
// gravitationally lensed light: the far side of the disk bent over the top
for (w, a) in [(CGFloat(40), CGFloat(0.14)), (22, 0.32), (9, 0.95)] {
  ctx.saveGState()
  ctx.setLineWidth(w); ctx.setLineCap(.round)
  ctx.addArc(center: CGPoint(x: c.x, y: c.y-6), radius: 128, startAngle: .pi*0.04, endAngle: .pi*0.96, clockwise: false)
  ctx.replacePathWithStrokedPath(); ctx.clip()
  ctx.drawLinearGradient(grad([col(1.0,0.62,0.30,a), col(1.0,0.92,0.75,a), col(1.0,0.62,0.30,a)], [0,0.5,1]), start: CGPoint(x: c.x-130, y: c.y), end: CGPoint(x: c.x+130, y: c.y), options: [])
  ctx.restoreGState()
}
// event horizon with a thin photon ring
ctx.setFillColor(col(0,0,0)); ctx.fillEllipse(in: CGRect(x: c.x-96, y: c.y-96, width: 192, height: 192))
ctx.setStrokeColor(col(1.0,0.90,0.75,0.9)); ctx.setLineWidth(3); ctx.strokeEllipse(in: CGRect(x: c.x-97, y: c.y-97, width: 194, height: 194))
disk(front: true)
// glass highlight
ctx.drawRadialGradient(grad([col(1,1,1,0.28), col(1,1,1,0)], [0,1]), startCenter: CGPoint(x: c.x-110, y: c.y+140), startRadius: 0, endCenter: CGPoint(x: c.x-110, y: c.y+140), endRadius: 150, options: [])
ctx.restoreGState()
// orb rim
ctx.setStrokeColor(col(0.6,0.85,1.0,0.35)); ctx.setLineWidth(3); ctx.strokeEllipse(in: CGRect(x: c.x-orbR, y: c.y-orbR, width: 2*orbR, height: 2*orbR))

// Orbit ring carrying the three stars; its end sweeps out as the Q's tail.
ctx.saveGState()
ctx.translateBy(x: c.x, y: c.y); ctx.rotate(by: -0.42)
let orx: CGFloat = 330, ory: CGFloat = 120
let orbit = CGMutablePath()
orbit.addEllipse(in: CGRect(x: -orx, y: -ory, width: 2*orx, height: 2*ory))
ctx.addPath(orbit); ctx.setStrokeColor(col(0.75,0.88,1.0,0.55)); ctx.setLineWidth(7); ctx.strokePath()
// stars on the orbit (front side)
func star(_ p: CGPoint, _ r: CGFloat) {
  ctx.saveGState()
  ctx.drawRadialGradient(grad([col(0.75,0.88,1.0,0.75), col(0.75,0.88,1.0,0)], [0,1]), startCenter: p, startRadius: 0, endCenter: p, endRadius: r*3.2, options: [])
  ctx.setFillColor(col(1,1,1))
  let s = CGMutablePath()
  s.move(to: CGPoint(x: p.x, y: p.y + r*2.1)); s.addQuadCurve(to: CGPoint(x: p.x + r*2.1, y: p.y), control: p)
  s.addQuadCurve(to: CGPoint(x: p.x, y: p.y - r*2.1), control: p); s.addQuadCurve(to: CGPoint(x: p.x - r*2.1, y: p.y), control: p)
  s.addQuadCurve(to: CGPoint(x: p.x, y: p.y + r*2.1), control: p); s.closeSubpath()
  ctx.addPath(s); ctx.fillPath()
  ctx.fillEllipse(in: CGRect(x: p.x-r*0.55, y: p.y-r*0.55, width: r*1.1, height: r*1.1))
  ctx.restoreGState()
}
for (i, t) in [CGFloat(-2.25), -1.85, -1.45].enumerated() {
  star(CGPoint(x: orx*cos(t), y: ory*sin(t)), i == 1 ? 13 : 11)
}
ctx.restoreGState()
// Q tail: the orbit's lower-right edge sweeps outward into a tapered tail
ctx.saveGState()
ctx.translateBy(x: c.x, y: c.y); ctx.rotate(by: -0.42)
let t0: CGFloat = -0.30
let p0 = CGPoint(x: orx*cos(t0), y: ory*sin(t0))
let tip = CGPoint(x: p0.x + 150, y: p0.y - 120)
let tailPath = CGMutablePath()
tailPath.move(to: CGPoint(x: p0.x - 6, y: p0.y + 4))
tailPath.addQuadCurve(to: tip, control: CGPoint(x: p0.x + 70, y: p0.y - 10))
tailPath.addQuadCurve(to: CGPoint(x: p0.x + 4, y: p0.y - 6), control: CGPoint(x: p0.x + 60, y: p0.y - 40))
tailPath.closeSubpath()
ctx.addPath(tailPath); ctx.clip()
ctx.drawLinearGradient(grad([col(0.75,0.88,1.0,0.95), col(0.75,0.88,1.0,0.0)], [0,1]), start: p0, end: tip, options: [])
ctx.restoreGState()
ctx.restoreGState()
ctx.addPath(tilePath); ctx.setStrokeColor(col(1,1,1,0.10)); ctx.setLineWidth(4); ctx.strokePath()
img.unlockFocus()
let rep = NSBitmapImageRep(data: img.tiffRepresentation!)!
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
