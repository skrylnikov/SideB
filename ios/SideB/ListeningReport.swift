import Charts
import SwiftUI
import UniformTypeIdentifiers

extension Font {
  static func sideTitle(_ size: CGFloat, relativeTo style: TextStyle = .title2) -> Font {
    .custom("Manrope-ExtraBold", size: size, relativeTo: style)
  }
}
extension Color {
  static let coral = Color(red: 1, green: 0.376, blue: 0.212)
  static let sleeveGlow = LinearGradient(
    colors: [Color(red: 1, green: 0.88, blue: 0.71), Color(red: 1, green: 0.43, blue: 0.23)],
    startPoint: .topLeading, endPoint: .bottomTrailing)
}

private struct PNGCard: FileDocument {
  static var readableContentTypes: [UTType] { [.png] }
  var data: Data
  init(_ data: Data) { self.data = data }
  init(configuration: ReadConfiguration) throws {
    guard let data = configuration.file.regularFileContents else {
      throw CocoaError(.fileReadCorruptFile)
    }
    self.data = data
  }
  func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
    FileWrapper(regularFileWithContents: data)
  }
}

struct ListeningReport: View {
  let events: [Listen]
  @State private var period = 30
  @State private var stats: ListeningStats?
  @State private var card: PNGCard?
  @State private var exporting = false
  @State private var error = false
  private var label: String { period == 0 ? "Всё время" : "Последние \(period) дней" }

  private func ranking(_ title: String, _ totals: [String: Int], previous: [String: Int] = [:])
    -> some View
  {
    let top = totals.sorted { $0.value == $1.value ? $0.key < $1.key : $0.value > $1.value }.prefix(
      5)
    return VStack(alignment: .leading, spacing: 12) {
      if !top.isEmpty {
        Text(title).font(.sideTitle(21))
        ForEach(Array(top), id: \.key) { row in
          HStack {
            Text(row.key).lineLimit(2)
            Spacer()
            let delta = row.value - (previous[row.key] ?? 0)
            if !previous.isEmpty && delta != 0 {
              Text(delta.formatted(.number.sign(strategy: .always()))).font(.caption)
                .foregroundStyle(.secondary)
            }
            Text(String(row.value)).monospacedDigit().bold()
          }
        }
      }
    }
  }
  private func hero(_ s: ListeningStats) -> some View {
    VStack(alignment: .leading, spacing: 10) {
      Text("SideB · " + label).font(.sideTitle(15, relativeTo: .headline)).padding(.trailing, 56)
      Text(s.timed > 0 ? "\(Int((s.seconds/60).rounded())) мин" : "— мин")
        .font(.sideTitle(43, relativeTo: .largeTitle)).lineLimit(1).minimumScaleFactor(0.55)
        .padding(.trailing, 36)
      HStack(alignment: .top, spacing: 16) {
        metric("Прослушано", s.count)
        metric("Исполнителей", s.artists.count)
        metric("Новых", s.discoveries)
      }
    }.padding(20).frame(maxWidth: .infinity, alignment: .leading)
      .background(alignment: .topTrailing) {
        Circle().fill(.black.opacity(0.83)).frame(width: 98, height: 98)
          .overlay { Circle().fill(Color.coral).frame(width: 34) }.offset(x: 30, y: -24)
      }
      .foregroundStyle(Color(white: 0.1)).background(Color.sleeveGlow).clipShape(
        RoundedRectangle(cornerRadius: 20))
  }
  private func metric(_ name: String, _ value: Int) -> some View {
    VStack(alignment: .leading) {
      Text(String(value)).font(.sideTitle(22))
      Text(name).font(.caption).minimumScaleFactor(0.8)
    }
  }
  private func save(_ s: ListeningStats) {
    let view = VStack(alignment: .leading, spacing: 24) {
      hero(s)
      ranking("Исполнители", s.artists).padding(.horizontal, 12)
      Spacer(minLength: 0)
    }.font(.system(size: 16)).padding(18).frame(width: 360, height: 480)
      .background(Color(white: 0.1)).foregroundStyle(.white)
      .environment(\.dynamicTypeSize, .medium)
    let renderer = ImageRenderer(content: view)
    renderer.scale = 3
    #if os(macOS)
      let data = renderer.cgImage.flatMap {
        NSBitmapImageRep(cgImage: $0).representation(using: .png, properties: [:])
      }
    #else
      let data = renderer.uiImage?.pngData()
    #endif
    if let data {
      card = PNGCard(data)
      exporting = true
    } else {
      error = true
    }
  }
  private func activity(_ s: ListeningStats) -> some View {
    let calendar = Calendar.current
    let today = calendar.startOfDay(for: Date())
    let dates = (0..<(period == 0 ? 365 : period)).reversed().compactMap {
      calendar.date(byAdding: .day, value: -$0, to: today)
    }
    return VStack(alignment: .leading, spacing: 8) {
      Text(period == 0 ? "Последние 365 дней" : "Активность").font(.sideTitle(21))
      Chart(dates, id: \.self) { date in
        BarMark(x: .value("День", date, unit: .day), y: .value("Прослушивания", s.days[date] ?? 0))
          .foregroundStyle(Color.coral).cornerRadius(3)
      }.frame(height: 130)
    }
  }
  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 20) {
        Picker("Период", selection: $period) {
          ForEach([7, 30, 90, 365, 0], id: \.self) { n in
            Text(n == 0 ? "Всё" : "\(n) дн.").tag(n)
          }
        }.pickerStyle(.segmented).labelsHidden()
        if let s = stats {
          if s.count == 0 {
            Text("Нет завершённых прослушиваний за этот период.")
          } else {
            hero(s)
            Text(
              "Учитываются завершённые треки. Длительность известна для \(s.timed) из \(s.count)."
            ).font(.footnote).foregroundStyle(.secondary)
            Button("Сохранить карточку PNG", systemImage: "square.and.arrow.down") { save(s) }
            activity(s)
            ranking("Исполнители", s.artists, previous: s.earlier)
            if !s.earlier.isEmpty {
              Text("Изменения показаны относительно предыдущего периода.").font(.caption)
                .foregroundStyle(.secondary)
            }
            ranking("Треки", s.songs)
            ranking("Альбомы", s.albums)
            ranking("Жанры", s.genres)
            ranking("Десятилетия", s.decades)
          }
        } else {
          ProgressView()
        }
      }.padding(20).frame(maxWidth: 720, alignment: .leading)
    }
    .task(id: period) {
      stats = nil
      let days = period
      let next = await Task.detached { ListeningStats.report(events, period: days) }.value
      if !Task.isCancelled { stats = next }
    }
    .fileExporter(
      isPresented: $exporting, document: card, contentType: .png, defaultFilename: "SideB"
    ) { result in
      if case .failure = result { error = true }
    }
    .alert("Не удалось сохранить карточку", isPresented: $error) { Button("OK") {} }
  }
}
