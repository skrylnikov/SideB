import SwiftUI

struct DownloadSettings: View {
  let player: Player
  let store: Offline
  @AppStorage("appearance") private var theme = Appearance.system
  @AppStorage("vinyl.pressing") private var vinyl = Pressing.classic
  @State private var equalizer = false
  @State private var connect = false
  @AppStorage("guest.utpFastStart") private var utpFastStart = true
  @State private var confirmPeers = false
  @State private var confirmReset = false
  private func option<T>(_ key: WritableKeyPath<Offline.Preferences, T>) -> Binding<T> {
    Binding(
      get: { store.preferences[keyPath: key] },
      set: { value in player.configure { $0[keyPath: key] = value } })
  }
  private func size(_ bytes: Int64) -> String {
    ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
  }
  var body: some View {
    Form {
      Section("Оформление") {
        Picker("Тема", selection: $theme) {
          ForEach(Appearance.allCases, id: \.self) { Text($0.rawValue).tag($0) }
        }.pickerStyle(.segmented)
        Picker("Винил", selection: $vinyl) {
          ForEach(Pressing.allCases, id: \.self) { Text($0.title).tag($0) }
        }
        Text("В режиме «Авто» лайк окрашивает чёрный винил в цвет альбома.").font(.footnote)
          .foregroundStyle(.secondary)
      }
      Section("Воспроизведение") {
        Button {
          equalizer = true
        } label: {
          LabeledContent("Эквалайзер", value: player.equalizer.enabled ? "Вкл." : "Выкл.")
        }
        Picker(
          "Переходы",
          selection: Binding(get: { player.transition }, set: { player.transition = $0 })
        ) {
          ForEach(Transition.allCases, id: \.self) { Text($0.rawValue).tag($0) }
        }
        Toggle(
          "Выравнивать громкость",
          isOn: Binding(
            get: { store.preferences.normalize == true },
            set: { enabled in player.configure { $0.normalize = enabled } }))
        Text(
          player.guest != nil
            ? "Для Opus используем метку громкости R128, если она есть в записи."
            : "ReplayGain приглушает громкие записи. При первом прослушивании анализ может занять несколько секунд."
        ).font(.footnote).foregroundStyle(.secondary)
      }
      Section("Источники музыки") {
        if player.guest != nil {
          NavigationLink("Музыка на iPhone") { MusicSourceSettings(player: player, store: store) }
          Button("Подключить свой сервер") { connect = true }
            .sheet(isPresented: $connect) { LoginView(player: player) }
        } else {
          LabeledContent("Сервер", value: player.api?.root.host ?? "")
          Toggle("Использовать сервер", isOn: Binding(
            get: { !player.serverPaused }, set: { player.pauseServer(!$0) }))
            .disabled(player.busy)
          if player.serverPaused {
            Text("Доступны загрузки и включённые источники. Лайки, история и плейлисты синхронизируются при подключении.").font(.footnote)
          }
        }
        Toggle("Загрузка от пиров (P2P)", isOn: Binding(
          get: { player.meshReader != nil },
          set: { if $0 { confirmPeers = true } else { player.allowPublicPeers(false) } }))
          .alert("Включить SiftMesh и Z-Torrent?", isPresented: $confirmPeers) {
            Button("Включить P2P") { player.allowPublicPeers(true) }
            Button("Отмена", role: .cancel) {}
          } message: {
            Text("Пиры видят ваш IP и хеш раздачи, хранители — IP и поисковые запросы. Музыка и обложки могут загружаться автоматически по BitTorrent. Вы отвечаете за соблюдение авторских прав. Используйте только записи, на которые у вас есть разрешение.")
          }
        Text("Поиск в SiftMesh и загрузка через Z-Torrent могут ускорить получение треков. По умолчанию используется Wi-Fi.")
          .font(.footnote).foregroundStyle(.secondary)
        if let guest = player.meshReader {
          Toggle(
            "SiftMesh по сотовой сети",
            isOn: Binding(
              get: { guest.cellular }, set: { player.allowGuestCellular($0) }))
          Toggle("Быстрый старт µTP", isOn: $utpFastStart)
          Text("iPhone быстрее подтверждает первые пакеты. Изменение действует со следующего сеанса P2P или после перезапуска приложения.")
            .font(.footnote).foregroundStyle(.secondary)
        }
      }
      Section("Качество звука") {
        Picker(
          "Стриминг",
          selection: Binding(
            get: { store.preferences.mode },
            set: { mode in player.configure { $0.streaming = mode } })
        ) {
          ForEach([StreamingMode.adaptive, .high, .compact], id: \.self) { Text($0.label).tag($0) }
        }
        Picker(
          "Загрузки",
          selection: Binding(
            get: { store.preferences.downloads },
            set: { value in player.configure { $0.downloadMode = value } })
        ) {
          ForEach([StreamingMode.high, .compact], id: \.self) { Text($0.label).tag($0) }
          if player.guest == nil { Text(StreamingMode.original.label).tag(StreamingMode.original) }
        }
        Text("Качество загрузки применяется к новым файлам. Сохранённые треки остаются в приоритете.").font(.footnote).foregroundStyle(.secondary)
        Text(
          player.guest != nil
            ? "В режиме «Авто» плеер выбирает Opus 160 кбит/с и может перейти на 64 кбит/с, если так будет быстрее. Качество зависит от доступных файлов раздачи."
            : "Авто начинает с Opus 160 кбит/с. Если звук загружается слишком медленно, плеер переходит на 64 кбит/с. При стабильной загрузке качество повышается со следующего трека. Изменения применяются со следующего трека. Скачанные файлы всегда в приоритете."
        ).font(.footnote).foregroundStyle(.secondary)
      }
      if !player.starts.isEmpty {
        Section {
          DisclosureGroup("Время запуска") {
            ForEach(player.starts) { sample in
              LabeledContent {
                Text("\(sample.milliseconds) мс").monospacedDigit()
              } label: {
                Text(sample.title).lineLimit(1)
                Text(sample.source + (sample.prepared ? " · подготовлен" : ""))
                  .font(.caption).foregroundStyle(.secondary)
                if let details = sample.details {
                  Text(details).font(.caption2).monospacedDigit().foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                }
              }
            }
          }
        } footer: {
          Text(
            "Последние 20 запусков до начала воспроизведения. Для Z-Torrent время до подключения пира приблизительное и показано, если удалось заметить соединение до первого блока. История хранится в памяти приложения."
          )
        }
      }
      Section("На iPhone") {
        LabeledContent("Закреплено", value: size(store.bytes - store.cachedBytes))
        LabeledContent("Автокеш", value: size(store.cachedBytes))
        Picker("Лимит кеша", selection: option(\.limitMB)) {
          Text("Выключен").tag(0)
          ForEach([128, 256, 512, 1024, 2048, 4096], id: \.self) { n in
            Text(n < 1024 ? "\(n) МБ" : "\(n/1024) ГБ").tag(n)
          }
        }
        Picker("Скачивать вперёд", selection: option(\.ahead)) {
          Text("Авто").tag(AheadPlan.automatic)
          Text("Выкл.").tag(0)
          ForEach([1, 2, 3, 5, 10], id: \.self) { Text(String($0)).tag($0) }
        }.disabled(store.preferences.limitMB == 0)
        if store.preferences.ahead == AheadPlan.automatic && store.preferences.limitMB > 0 {
          Text("По Wi-Fi загружаются 2 трека вперёд, при разрешённой сотовой связи — 3. После перебоев — до 10 треков, пока хватает места в кеше. Это увеличивает расход трафика.")
            .font(.footnote).foregroundStyle(.secondary)
        }
        Button("Очистить автокеш", role: .destructive) { player.clearCache() }.disabled(
          store.cachedBytes == 0)
        Text(
          player.meshReader == nil
            ? "При очистке остаются закреплённые треки, текущий и следующий. Кеш пополняется по Wi-Fi без ограничений трафика."
            : "При очистке остаются закреплённые треки, текущий и следующий. Треки очереди скачиваются заранее по Wi-Fi и по разрешённой сотовой сети без режима экономии данных."
        ).font(.footnote).foregroundStyle(.secondary)
      }
      if player.automatic.track != nil || player.automatic.problem != nil {
        Section("Автозагрузка") {
          if let title = player.automatic.track?.title {
            Label(title, systemImage: "arrow.down.circle").lineLimit(1)
          }
          if let problem = player.automatic.problem { Text(problem).foregroundStyle(.secondary) }
        }
      }
      Section("Миксы по Wi-Fi") {
        ForEach(Mix.allCases, id: \.self) { mix in
          Toggle(
            mix.title,
            isOn: Binding(
              get: { store.preferences.mixes?.contains(mix) == true },
              set: { player.setMix(mix, enabled: $0) }
            )
          ).disabled(
            store.preferences.limitMB == 0 && store.preferences.mixes?.contains(mix) != true)
        }
        Text(
          "Миксы используют выбранное качество загрузки. Миксы и предзагрузка делят лимит кеша. Закреплённые треки не удаляются. Когда места мало, загружается часть каждого микса."
        ).font(.footnote).foregroundStyle(.secondary)
      }
      Section("Любимые") {
        Toggle("Скачивать по Wi-Fi", isOn: option(\.autoFavorites))
        Text("Все любимые треки закрепляются вне лимита кеша. Снятие лайка не удаляет файл.").font(
          .footnote
        ).foregroundStyle(.secondary)
        if !player.downloads.favoritePending.isEmpty {
          LabeledContent("Любимых в очереди", value: String(player.downloads.favoritePending.count))
        }
      }
      Section("Лайки и прослушивания") {
        if player.guest != nil {
          Text("Лайки и история остаются на этом iPhone.")
        } else {
          LabeledContent("Ожидают отправки", value: String(store.journal.unsent))
        }
        if let name = store.journal.rejectedList {
          Text("Сервер отклонил плейлист «\(name)». Измените его и сохраните снова.")
        }
        if let message = store.journal.storageError ?? player.session.syncProblem {
          Text(message).foregroundStyle(.secondary)
        }
        if player.guest == nil && !player.serverPaused {
          Button(player.offline ? "Подключиться и отправить" : "Синхронизировать") {
            Task { await player.refresh() }
          }.disabled(player.busy || player.session.syncing)
        }
      }
      if player.guest != nil {
        Section("Данные на iPhone") {
          Button("Сбросить локальный профиль", role: .destructive) { confirmReset = true }
            .disabled(player.busy)
            .confirmationDialog("Сбросить локальный профиль?", isPresented: $confirmReset,
              titleVisibility: .visible) {
              Button("Удалить локальные данные", role: .destructive) { player.resetGuest() }
              Button("Отмена", role: .cancel) {}
            } message: {
              Text("С этого iPhone удалятся лайки, история, плейлисты, очередь, настройки и все локальные загрузки. Откроется новая локальная библиотека. Данные сервера сохранятся.")
            }
        }
      }
    }.sidePage().sheet(isPresented: $equalizer) { EqualizerSheet(player: player) }.navigationTitle(
      "Настройки"
    ).navigationBarTitleDisplayMode(.inline)
  }
}
