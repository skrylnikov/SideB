import AppIntents
import SwiftUI
import WidgetKit

struct QuickEntry: TimelineEntry { let date: Date }
struct Provider: TimelineProvider {
  func placeholder(in context: Context) -> QuickEntry { QuickEntry(date: .now) }
  func getSnapshot(in context: Context, completion: @escaping (QuickEntry) -> Void) {
    completion(placeholder(in: context))
  }
  func getTimeline(in context: Context, completion: @escaping (Timeline<QuickEntry>) -> Void) {
    completion(Timeline(entries: [placeholder(in: context)], policy: .never))
  }
}

struct QuickView: View {
  @Environment(\.widgetFamily) private var family
  private let accent = Color(red: 1, green: 0.43, blue: 0.31)
  func key(_ action: SideBAction, large: Bool = false) -> some View {
    Button(intent: SideBIntent(action)) {
      HStack {
        Image(systemName: action.command.symbol)
        if large {
          Text(action.command.title).font(.subheadline.bold()).lineLimit(1).minimumScaleFactor(0.7)
        }
      }.frame(maxWidth: .infinity, minHeight: 38)
        .foregroundStyle(large ? Color.black : Color.white)
        .background(large ? accent : Color.white.opacity(0.13), in: Capsule())
    }.buttonStyle(.plain).accessibilityLabel(action.command.title)
  }
  var body: some View {
    Group {
      if family == .accessoryCircular {
        Button(intent: SideBIntent(.wave)) {
          Image(systemName: "waveform.circle.fill").font(.title)
        }.buttonStyle(.plain).accessibilityLabel("Моя волна")
      } else {
        VStack(spacing: 8) {
          HStack {
            Image(systemName: "record.circle").foregroundStyle(accent)
            Text("SIDE B").tracking(2).font(.caption.bold())
            Spacer()
          }
          HStack {
            key(.wave, large: true)
            if family == .systemMedium { key(.favorites, large: true) }
          }
          HStack {
            key(.previous)
            key(.toggle)
            key(.next)
            if family == .systemMedium {
              key(.like)
              key(.downloads)
            }
          }
        }.foregroundStyle(.white)
      }
    }.containerBackground(for: .widget) {
      LinearGradient(
        colors: [
          Color(red: 0.10, green: 0.09, blue: 0.15), Color(red: 0.33, green: 0.12, blue: 0.19),
        ], startPoint: .topLeading, endPoint: .bottomTrailing)
    }
  }
}
@main struct SideBWidget: Widget {
  var body: some WidgetConfiguration {
    StaticConfiguration(kind: "SideBQuick", provider: Provider()) { _ in QuickView() }
      .configurationDisplayName("SideB").description("Волна и управление плеером")
      .supportedFamilies([.systemSmall, .systemMedium, .accessoryCircular])
  }
}
