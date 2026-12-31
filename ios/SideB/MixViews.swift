import SwiftUI

struct MixShelf: View {
  let player: Player
  let api: API
  var body: some View {
    List {
      if player.mixes.building
        || player.mixes.indexLoading && player.saved?.mixBook.editions.isEmpty == true
      {
        ProgressView("Подбираем треки")
      }
      if let problem = player.mixes.problem {
        Text(problem)
        Button("Повторить") { player.refreshMixes(checkLibrary: true) }
      }
      Section("Для вас") {
        ForEach([Mix.daily, .discoveries, .forgotten], id: \.self) { mix in row(mix) }
      }
      Section("По настроению") {
        ForEach([Mix.calm, .energetic, .focus, .road], id: \.self) { mix in row(mix) }
      }
      if let store = player.saved {
        Section {
          NavigationLink("Настроить загрузки") { DownloadSettings(player: player, store: store) }
        } footer: {
          Text(
            player.offline
              ? "Показаны скачанные треки из последних подборок."
              : "Открытия обновляются по понедельникам, остальные миксы — каждый день. Для автоматической загрузки выберите миксы в настройках."
          )
        }
      }
    }.sidePage().navigationTitle("Миксы").onAppear { player.refreshMixes() }
  }
  @ViewBuilder private func row(_ mix: Mix) -> some View {
    let tracks = player.mixTracks(mix)
    let saved = tracks.count { player.saved?.hasFile($0) == true }
    NavigationLink {
      SongList(player: player, api: api, tracks: player.mixTracks(mix), collection: true)
        .navigationTitle(mix.title)
        .toolbar {
          if !player.offline, let store = player.saved {
            let enabled = store.preferences.mixes?.contains(mix) == true
            Button {
              player.setMix(mix, enabled: !enabled)
            } label: {
              Image(systemName: enabled ? "arrow.down.circle.fill" : "arrow.down.circle")
                .accessibilityLabel(enabled ? "Отключить автозагрузку" : "Загружать микс по Wi-Fi")
            }.disabled(!enabled && store.preferences.limitMB == 0)
          }
        }
    } label: {
      HStack(spacing: 14) {
        ZStack {
          let hue =
            (tracks.first?.coverHue ?? Double((Mix.allCases.firstIndex(of: mix) ?? 0) * 51 + 14))
            / 360
          Circle().fill(Color.waxBlack).frame(width: 48, height: 48).offset(x: 9)
          Circle().strokeBorder(.white.opacity(0.22)).frame(width: 38, height: 38).offset(x: 9)
          RoundedRectangle(cornerRadius: 9).fill(
            LinearGradient(
              colors: [
                Color(hue: hue, saturation: 0.53, brightness: 0.98),
                Color(hue: hue, saturation: 0.86, brightness: 0.64),
              ], startPoint: .topLeading, endPoint: .bottomTrailing)
          ).frame(width: 48, height: 48)
            .overlay(Image(systemName: mix.icon).font(.title2).foregroundStyle(.white))
            .offset(x: -5)
        }.frame(width: 64, height: 54)
        VStack(alignment: .leading, spacing: 4) {
          Text(mix.title).font(.headline)
          if tracks.isEmpty {
            Text(
              player.offline
                ? "Нет скачанных треков"
                : mix == .forgotten
                  ? "Нужны любимые треки, которые не звучали неделю" : "Пока нет подходящих треков"
            )
            .font(.caption).foregroundStyle(.secondary)
          } else {
            Text(tracks.prefix(3).map(\.artist).filter { !$0.isEmpty }.joined(separator: " · "))
              .font(.subheadline).lineLimit(1)
            Text("Треков: \(tracks.count) · Скачано: \(saved)").font(.caption).foregroundStyle(
              .secondary)
          }
        }
      }.padding(.vertical, 4)
    }.disabled(tracks.isEmpty)
  }
}

struct StatisticsView: View {
  let player: Player
  @State private var events: [Listen]?
  @State private var problem: String?

  private func load() async {
    events = nil
    problem = nil
    guard let history = player.history else { return }
    do {
      let result = try await history.statistics(tracks: player.songs)
      if history == player.history { events = result }
    } catch {
      if !Task.isCancelled && history == player.history { problem = error.localizedDescription }
    }
  }

  var body: some View {
    Group {
      if !player.profile.dates {
        Text("Для статистики по периодам нужна история с датами. Сейчас сохранение дат выключено.")
      } else if player.history == nil {
        Text("Подключитесь к серверу, чтобы загрузить историю.")
      } else if let events {
        ListeningReport(events: events)
      } else if let problem {
        VStack {
          Text(problem); Button("Повторить") { Task { await load() } }
        }
      } else {
        ProgressView("Загружаем историю")
      }
    }.sidePage().navigationTitle("Статистика")
      .task(id: player.history) { await load() }
      .refreshable { await load() }
  }
}
