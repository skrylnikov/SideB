import SwiftUI

enum Pressing: String, CaseIterable {
  case classic = "Чёрный"
  var title: String { self == .classic ? "Авто · по лайкам" : rawValue }
  case dyed = "Цветной"
  case fleck = "Брызги"
  case gold = "Золото"
}

struct Vinyl<Label: View>: View {
  let hue: Double
  let pressing: Pressing
  let angle: Double
  @ViewBuilder let label: () -> Label

  var body: some View {
    ZStack {
      ZStack {
        Circle().fill(wax)
        if pressing == .fleck {
          Canvas { c, size in
            for i in 0..<140 {
              let a = Double(i) * 2.39996
              let r = size.width * (0.2 + 0.28 * Double((i * 71) % 137) / 137)
              let width = size.width * Double(3 + i % 10) / 1000
              let pt = CGPoint(x: size.width / 2 + r * cos(a), y: size.height / 2 + r * sin(a))
              let dot = CGRect(
                x: pt.x, y: pt.y, width: width, height: width * (1 + Double(i % 3) / 2))
              c.fill(
                Path(ellipseIn: dot),
                with: .color((i % 3 == 0 ? Color.black : Color.paper).opacity(0.54)))
            }
          }
        }
        Circle().fill(Color.paper).scaleEffect(0.365)
        label().aspectRatio(1, contentMode: .fill).clipShape(Circle()).scaleEffect(0.365)
      }.rotationEffect(.degrees(angle))
      Circle().fill(
        AngularGradient(
          colors: [
            .clear, .white.opacity(0.22), .clear, .black.opacity(0.22), .clear,
            .white.opacity(0.17), .clear, .black.opacity(0.21), .clear,
          ], center: .center, startAngle: .degrees(-8), endAngle: .degrees(352))
      )
      .mask(
        Circle().strokeBorder(lineWidth: 1).hidden().overlay {
          GeometryReader { g in Circle().strokeBorder(lineWidth: g.size.width * 0.315) }
        })
      Canvas { context, size in
        let d = size.width
        for n in 0...68 {
          let inset = d * (0.012 + Double(n) * 0.00431)
          let rect = CGRect(origin: .zero, size: size).insetBy(dx: inset, dy: inset)
          let separator = n % 14 == 1
          context.stroke(
            Path(ellipseIn: rect),
            with: .color(
              separator ? .black.opacity(0.55) : .white.opacity(n % 3 == 0 ? 0.14 : 0.086)),
            lineWidth: d * (separator ? 0.006 : 0.00155))
        }
      }
      Circle().strokeBorder(.black.opacity(0.65), lineWidth: 1.5)
      Circle().strokeBorder(.white.opacity(0.18), lineWidth: 1).scaleEffect(0.985)
      Circle().strokeBorder(.white.opacity(0.23), lineWidth: 1).scaleEffect(0.38)
      Circle().fill(.black).scaleEffect(0.039)
      Circle().fill(
        LinearGradient(
          colors: [.white, .gray, .black], startPoint: .topLeading, endPoint: .bottomTrailing)
      ).scaleEffect(0.026)
    }.aspectRatio(1, contentMode: .fit)
  }

  private var wax: AngularGradient {
    let a = Color(hue: hue, saturation: 0.75, brightness: 0.53)
    let b = Color(hue: hue, saturation: 0.88, brightness: 0.26)
    let colors: [Color] =
      switch pressing {
      case .classic:
        [
          Color(white: 0.045), Color(white: 0.115), Color(white: 0.05), Color(white: 0.095),
          Color(white: 0.045),
        ]
      case .gold:
        [.brown, .yellow, .orange, Color(red: 1, green: 0.88, blue: 0.49), .brown, .yellow, .brown]
      default: [a, b, a, b, a]
      }
    return AngularGradient(colors: colors, center: .center)
  }
}

// Rotate the hit area with the arm, so a drag keeps its original owner
// even after the stylus crosses the edge of the disc.
private struct ArmTarget: Shape {
  func path(in rect: CGRect) -> Path {
    let scale = rect.width / 1134
    var path = Path()
    path.move(to: CGPoint(x: 53 * scale, y: 325 * scale))
    path.addLine(to: CGPoint(x: 53 * scale, y: 636 * scale))
    path.addLine(to: CGPoint(x: 95 * scale, y: 746 * scale))
    return path.strokedPath(
      StrokeStyle(lineWidth: max(44, scale * 105), lineCap: .round, lineJoin: .round))
  }
}

private struct Tonearm: View {
  var body: some View {
    Canvas { context, size in
      let scale = size.width / 1134
      context.scaleBy(x: scale, y: scale)
      let steel: [Color] = [
        Color(white: 0.14), .gray, Color(white: 0.99), Color(white: 0.74), Color(white: 0.17),
      ]
      func metal(_ rect: CGRect, _ radius: CGFloat) {
        let path = Path(roundedRect: rect, cornerRadius: radius)
        context.fill(
          path,
          with: .linearGradient(
            Gradient(colors: steel), startPoint: CGPoint(x: rect.minX, y: 0),
            endPoint: CGPoint(x: rect.maxX, y: 0)))
        context.stroke(path, with: .color(.black.opacity(0.75)), lineWidth: 2)
      }
      func ring(_ radius: CGFloat, _ color: Color) {
        let rect = CGRect(x: 53 - radius, y: 380 - radius, width: radius * 2, height: radius * 2)
        context.fill(Path(ellipseIn: rect), with: .color(color))
      }
      ring(52, Color(white: 0.075))
      metal(CGRect(x: 6, y: 333, width: 94, height: 94), 47)
      ring(42, Color(white: 0.13))
      var shaft = Path()
      shaft.move(to: CGPoint(x: 53, y: 313))
      shaft.addLine(to: CGPoint(x: 53, y: 636))
      shaft.addQuadCurve(to: CGPoint(x: 62, y: 665), control: CGPoint(x: 53, y: 651))
      shaft.addLine(to: CGPoint(x: 76, y: 688))
      context.stroke(shaft, with: .color(.black), lineWidth: 26)
      context.stroke(shaft, with: .color(.gray), lineWidth: 21)
      context.stroke(shaft, with: .color(.white.opacity(0.85)), lineWidth: 7)
      metal(CGRect(x: 23, y: 307, width: 60, height: 38), 8)
      for y in [315, 337] {
        context.fill(Path(CGRect(x: 25, y: y, width: 56, height: 5)), with: .color(.black))
      }
      context.fill(
        Path(CGRect(x: 38, y: 438, width: 30, height: 18)), with: .color(Color(white: 0.16)))
      ring(33, Color(white: 0.085))
      metal(CGRect(x: 39, y: 366, width: 28, height: 28), 14)
      var slot = Path()
      slot.move(to: CGPoint(x: 46, y: 387))
      slot.addLine(to: CGPoint(x: 60, y: 373))
      context.stroke(slot, with: .color(.black), lineWidth: 4)
      context.translateBy(x: 73, y: 673)
      context.rotate(by: .degrees(-17))
      context.fill(
        Path(roundedRect: CGRect(x: -18, y: 0, width: 36, height: 83), cornerRadius: 5),
        with: .color(Color(white: 0.11)))
      let head = Path(roundedRect: CGRect(x: -24, y: 18, width: 48, height: 52), cornerRadius: 5)
      context.fill(head, with: .color(.coral))
      context.stroke(head, with: .color(.black), lineWidth: 4)
      for x in [-12, 6] {
        context.fill(
          Path(ellipseIn: CGRect(x: x, y: 27, width: 6, height: 6)), with: .color(.black))
      }
      context.fill(Path(CGRect(x: -11, y: 56, width: 22, height: 5)), with: .color(.paper))
    }
  }
}

struct RecordDeck<Label: View>: View {
  let direction: Int
  let toggle: () -> Void
  let move: (Int) -> Void
  let dragArm: (CGFloat) -> Void
  let releaseArm: () -> Void
  let trackID: String
  let hue: Double
  let pressing: Pressing
  let playing: Bool
  let progress: Double
  let cue: Bool
  let rightArm: Bool
  @ViewBuilder let label: () -> Label
  @Environment(\.accessibilityReduceMotion) private var reduce
  @Environment(\.scenePhase) private var phase
  @State private var lifted = false
  @State private var previous: Disc?
  @State private var outgoing: Disc?
  @State private var slide = 0.0
  @State private var drag = 0.0
  struct Disc {
    let hue: Double
    let pressing: Pressing
    let label: () -> Label
  }
  private var disc: Disc { Disc(hue: hue, pressing: pressing, label: label) }
  @State private var spinStart: Date?
  @State private var rotation = 0.0
  @State private var cueStart: Double?
  private var spinning: Bool { playing && !cue && !reduce && phase == .active }
  private var arm: Double { (playing || cue) && !lifted ? -22 - min(1, max(0, progress)) * 39 : 4 }
  var body: some View {
    GeometryReader { g in
      let d = g.size.width / 1.134
      ZStack(alignment: .trailing) {
        if let old = outgoing {
          Vinyl(hue: old.hue, pressing: old.pressing, angle: rotation, label: old.label)
            .frame(width: d, height: d)
            .offset(x: d * (slide - Double(direction) * 1.36))
            .allowsHitTesting(false)
        }
        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: !spinning)) { tick in
          let elapsed = spinStart.map { max(0, tick.date.timeIntervalSince($0)) } ?? 0
          Vinyl(
            hue: hue, pressing: pressing,
            angle: rotation + elapsed * 360 / 13
              + (reduce ? 0 : (progress - (cueStart ?? progress)) * 360),
            label: label)
        }.frame(width: d, height: d)
          .shadow(color: .black.opacity(0.31), radius: d * 0.038, x: -d * 0.012, y: d * 0.038)
          .contentShape(Circle())
          .onTapGesture(perform: toggle)
          .simultaneousGesture(
            DragGesture(minimumDistance: 12, coordinateSpace: .global)
              .onChanged { v in
                if !reduce && abs(v.translation.width) > abs(v.translation.height) * 1.35 {
                  drag = max(-42, min(42, v.translation.width * 0.34))
                }
              }
              .onEnded { v in
                withAnimation(reduce ? nil : .smooth(duration: 0.18)) { drag = 0 }
                let dx = v.translation.width
                if abs(dx) > abs(v.translation.height) * 1.35
                  && (abs(dx) > d * 0.2
                    || (abs(dx) > 24 && abs(v.predictedEndTranslation.width) > d * 0.45))
                {
                  move(dx < 0 ? 1 : -1)
                }
              }
          )
          .offset(x: d * slide + drag)
          .animation(reduce ? nil : .easeInOut(duration: 0.38), value: pressing)
        Tonearm().frame(width: g.size.width, height: d)
          .shadow(color: .black.opacity(0.42), radius: cue ? 5 : 2, x: 2, y: cue ? 7 : 3)
          .contentShape(ArmTarget())
          .gesture(
            DragGesture(minimumDistance: 3, coordinateSpace: .global)
              .onChanged { v in dragArm(((rightArm ? -1 : 1) * v.translation.width - v.translation.height) / (d * 0.48)) }
              .onEnded { _ in releaseArm() }
          )
          .rotationEffect(.degrees(arm), anchor: UnitPoint(x: 53.0 / 1134, y: 0.38))
          .animation(reduce ? nil : .easeInOut(duration: cue ? 0.10 : 0.52), value: arm)
          .scaleEffect(x: rightArm ? -1 : 1, y: 1)
      }
    }
    .aspectRatio(1.134, contentMode: .fit)
    .onChange(of: spinning, initial: true) { _, active in
      if let start = spinStart {
        rotation = (rotation + Date().timeIntervalSince(start) * 360 / 13).truncatingRemainder(
          dividingBy: 360)
      }
      spinStart = active ? Date() : nil
    }
    .onChange(of: cue) { _, active in
      if active {
        cueStart = progress
      } else {
        if let cueStart, !reduce { rotation += (progress - cueStart) * 360 }
        cueStart = nil
      }
    }
    .onChange(of: pressing) { previous = disc }
    .task(id: trackID) {
      let old = previous
      previous = disc
      guard let old, !reduce else {
        outgoing = nil
        slide = 0
        lifted = false
        return
      }
      lifted = true
      outgoing = old
      slide = Double(direction) * 1.36
      do {
        try await Task.sleep(for: .milliseconds(32))
        withAnimation(.smooth(duration: 0.43)) { slide = 0 }
        try await Task.sleep(for: .milliseconds(440))
        outgoing = nil
        lifted = false
      } catch {}
    }
  }
}

struct DeckPress: ButtonStyle {
  @Environment(\.accessibilityReduceMotion) private var reduce
  @Environment(\.isEnabled) private var enabled
  func makeBody(configuration: Configuration) -> some View {
    configuration.label.contentShape(Rectangle())
      .opacity(!enabled ? 0.32 : configuration.isPressed ? 0.72 : 1)
      .scaleEffect(configuration.isPressed && !reduce ? 0.92 : 1)
      .animation(
        reduce ? nil : .spring(duration: 0.23, bounce: 0.28), value: configuration.isPressed)
  }
}

struct CueRuler: View {
  let levels: [UInt8]
  let duration: Double
  let position: Double
  @Binding var preview: Double?
  let seek: (Double) -> Void
  @Environment(\.accessibilityReduceMotion) private var reduce
  @State private var displayed: Double?
  @State private var grabOffset: CGFloat?

  private var bars: some View {
    Canvas { context, size in
      let length = size.width - 2
      let count = max(10, Int(length / 4.5))
      for i in 0...count {
        let from = i * levels.count / (count + 1)
        let to = (i + 1) * levels.count / (count + 1)
        let bins = levels.isEmpty ? levels[...] : levels[from..<max(from + 1, to)]
        let amplitude = bins.reduce(0) { $0 + Int($1) } / max(1, bins.count)
        let h = 2 + CGFloat(amplitude) / 255 * 30
        let tick = CGRect(x: length * CGFloat(i) / CGFloat(count), y: (size.height - h) / 2, width: 2, height: h)
        context.fill(Path(roundedRect: tick, cornerRadius: 1), with: .color(.white))
      }
    }
  }

  var body: some View {
    GeometryReader { geo in
      let inset: CGFloat = 6
      let length = max(1, geo.size.width - 2 * inset)
      let total = max(0.01, duration)
      let fraction = min(1, max(0, (preview ?? displayed ?? position) / total))
      let x = inset + length * fraction
      ZStack(alignment: .leading) {
        Color.ink.opacity(0.25)
          .overlay(alignment: .leading) { Color.coral.frame(width: x) }
          .mask { bars.padding(.horizontal, inset - 1) }
        Capsule().fill(Color.ink).frame(width: 2, height: 36)
          .background { Capsule().fill(Color.paper).padding(-1.5) }
          .overlay(alignment: .top) {
            Circle().fill(Color.ink).frame(width: 7, height: 7)
              .overlay { Circle().stroke(Color.paper, lineWidth: 1.5) }
              .scaleEffect(preview == nil ? 1 : 1.4)
              .animation(reduce ? nil : .easeInOut(duration: 0.14), value: preview != nil)
              .offset(y: -3)
          }
          .offset(x: x - 1)
      }.contentShape(Rectangle())
        .gesture(
          DragGesture(minimumDistance: 0).onChanged { e in
            if grabOffset == nil {
              let delta = e.startLocation.x - x
              grabOffset = abs(delta) < 10 ? delta : 0
            }
            let point = e.location.x - (grabOffset ?? 0) - inset
            preview = max(0, min(duration - 0.1, duration * point / length))
          }.onEnded { _ in
            if let preview { seek(preview) }
            grabOffset = nil
            preview = nil
          })
        .onChange(of: preview) { _, value in
          if value != nil { displayed = nil }
        }
        .onChange(of: position) { old, new in
          guard preview == nil else { return }
          let step = new - old
          let animate = !reduce && step > 0 && step < 0.85
          withAnimation(animate ? .linear(duration: min(step, 0.5)) : nil) {
            displayed = new
          }
        }
    }.frame(height: 44)
      .accessibilityElement(children: .ignore).accessibilityLabel("Перемотка").accessibilityValue(
        clock(preview ?? position)
      )
      .accessibilityAdjustableAction { d in
        seek(max(0, min(duration, position + (d == .increment ? 10 : -10))))
      }
  }
}
