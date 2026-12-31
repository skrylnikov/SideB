import AVFoundation
import SwiftUI

enum EQPreset: String, CaseIterable {
  case flat = "Ровно"
  case bass = "Бас"
  case voice = "Голос"
  case warm = "Тепло"
  case crisp = "Детали"
  case night = "Ночь"
  var bands: [Int] {
    switch self {
    case .flat: [0, 0, 0, 0, 0]
    case .bass: [5, 3, 0, -1, 1]
    case .voice: [-4, -2, 2, 4, 0]
    case .warm: [2, 3, 1, -1, -3]
    case .crisp: [-1, -2, 0, 2, 4]
    case .night: [-5, -2, 1, 0, -3]
    }
  }
}

@Observable @MainActor final class Equalizer {
  private(set) var enabled = UserDefaults.standard.bool(forKey: "eq.active")
  private(set) var bands: [Int] = EQPreset.flat.bands
  private(set) var problem: String?
  var preset: EQPreset? { EQPreset.allCases.first { $0.bands == bands } }
  init() {
    if let saved = UserDefaults.standard.array(forKey: "eq.gains") as? [Int], saved.count == 5,
      saved.allSatisfy({ (-9...9).contains($0) })
    {
      bands = saved
    }
    publish()
  }
  private func publish() {
    let bits = bands.enumerated().reduce(UInt64(0)) { result, pair in
      result | (UInt64(UInt8(truncatingIfNeeded: pair.element)) << (pair.offset * 8))
    }
    SBSetBands(enabled ? bits : 0)
  }
  func set(_ values: [Int], active: Bool) {
    guard values.count == 5 else { return }
    bands = values.map { min(9, max(-9, $0)) }
    enabled = active
    UserDefaults.standard.set(enabled, forKey: "eq.active")
    UserDefaults.standard.set(bands, forKey: "eq.gains")
    publish()
  }
  func install(_ item: AVPlayerItem) {
    guard enabled, item.audioMix == nil else { return }
    Task { [weak item] in
      do {
        guard let asset = item?.asset,
          let first = try await asset.loadTracks(withMediaType: .audio).first
        else { return }
        let id = first.trackID
        guard let item, self.enabled, item.audioMix == nil else { return }
        problem = SBInstallFilter(item, id) ? nil : "Не удалось включить эквалайзер."
      } catch {
        if item != nil && self.enabled { problem = "Эквалайзер недоступен для этой записи." }
      }
    }
  }
}

#if os(iOS)
  struct EqualizerSheet: View {
    let player: Player
    @Environment(\.dismiss) private var dismiss
    private var eq: Equalizer { player.equalizer }
    private let frequencies = ["60 Гц", "230 Гц", "910 Гц", "3,6 кГц", "12 кГц"]
    var body: some View {
      NavigationStack {
        Form {
          Section {
            Toggle(
              "Эквалайзер",
              isOn: Binding(get: { eq.enabled }, set: { player.adjustEQ(eq.bands, active: $0) }))
            if eq.enabled, let problem = eq.problem {
              Text(problem).font(.footnote).foregroundStyle(.secondary)
            }
          }
          Section("Пресеты") {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 85))], spacing: 9) {
              ForEach(EQPreset.allCases, id: \.self) { preset in
                Button {
                  player.adjustEQ(preset.bands, active: true)
                } label: {
                  Text(preset.rawValue).font(.subheadline.weight(.medium)).frame(
                    maxWidth: .infinity, minHeight: 44
                  )
                  .background(
                    eq.preset == preset && eq.enabled ? Color.coral : Color.secondary.opacity(0.1),
                    in: Capsule()
                  )
                  .foregroundStyle(eq.preset == preset && eq.enabled ? Color.black : Color.primary)
                }.buttonStyle(.plain)
              }
            }.padding(.vertical, 4)
          }
          Section {
            ForEach(frequencies.indices, id: \.self) { i in
              HStack {
                Text(frequencies[i]).font(.caption.weight(.medium)).frame(
                  width: 58, alignment: .leading)
                Slider(
                  value: Binding(
                    get: { Double(eq.bands[i]) },
                    set: { value in
                      var next = eq.bands
                      next[i] = Int(value.rounded())
                      player.adjustEQ(next, active: true)
                    }), in: -9...9, step: 1
                ).accessibilityLabel(frequencies[i]).accessibilityValue("\(eq.bands[i]) дБ")
                Text(String(format: "%+d", eq.bands[i])).font(.subheadline.monospacedDigit()).frame(
                  width: 30)
              }
            }
          } header: {
            Text("Уровень, дБ")
          } footer: {
            Text("При усилении частот плеер оставляет запас громкости, чтобы избежать перегрузки.")
          }
          Button("Сбросить настройки") { player.adjustEQ(EQPreset.flat.bands, active: false) }
        }.sidePage().navigationTitle("Эквалайзер").navigationBarTitleDisplayMode(.inline)
          .toolbar { Button("Готово") { dismiss() } }
      }.tint(.coral)
    }
  }

#endif
