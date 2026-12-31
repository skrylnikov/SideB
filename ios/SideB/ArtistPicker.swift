import SwiftUI

struct ArtistPicker: View {
  let artists: [String]
  let selected: Set<String>
  var loading = false
  var message = ""
  var cellular: Binding<Bool>?
  var onSearch: ((String) -> Void)?
  var onRefresh: (() -> Void)?
  let onDone: (Set<String>) -> Void

  @Environment(\.dismiss) private var dismiss
  @State private var choices: Set<String> = []
  @State private var query = ""

  private func finish(_ names: Set<String>) {
    dismiss()
    onDone(names)
  }

  var body: some View {
    NavigationStack {
      let names = Set(artists).union(selected).union(choices).filter {
        !$0.isEmpty && (query.isEmpty || $0.localizedCaseInsensitiveContains(query))
      }.sorted { $0.localizedStandardCompare($1) == .orderedAscending }
      List {
        Section {
          if let cellular { Toggle("Разрешить сотовую сеть", isOn: cellular) }
          if loading {
            ProgressView()
          } else if !message.isEmpty {
            Text(message).foregroundStyle(.secondary)
          } else if names.isEmpty {
            Text("Нет исполнителей").foregroundStyle(.secondary)
          }
          ForEach(names, id: \.self) { name in
            let liked = choices.contains(name)
            Button {
              if liked { choices.remove(name) } else { choices.insert(name) }
            } label: {
              HStack {
                Text(name).foregroundStyle(Color.ink)
                Spacer()
                Image(systemName: liked ? "heart.fill" : "heart").foregroundStyle(Color.coral)
              }.contentShape(Rectangle())
            }.accessibilityValue(liked ? "Нравится" : "Не выбрано")
          }
        } header: {
          Text("Выберите 3–5 исполнителей для первой волны. Можно начать с одного.")
            .textCase(nil)
        }
      }
      .navigationTitle("Кто вам нравится?")
      .searchable(text: $query, prompt: "Исполнитель")
      .onSubmit(of: .search) {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if !term.isEmpty { onSearch?(term) }
      }
      .toolbar {
        ToolbarItem(placement: .cancellationAction) {
          Button(selected.isEmpty ? "Пропустить" : "Отмена") {
            if selected.isEmpty { finish([]) } else { dismiss() }
          }
        }
        if let onRefresh {
          ToolbarItem(placement: .primaryAction) {
            Button("Обновить", systemImage: "arrow.clockwise") {
              query = ""
              onRefresh()
            }.disabled(loading)
          }
        }
      }
      .safeAreaInset(edge: .bottom) {
        Button {
          finish(choices)
        } label: {
          Text(choices.isEmpty ? "Сбросить выбор" : "Запустить волну · \(choices.count)")
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent).controlSize(.large)
        .disabled(choices.isEmpty && selected.isEmpty)
        .padding().background(.bar)
      }
    }
    .onAppear { choices = selected }
    .interactiveDismissDisabled(selected.isEmpty)
  }
}
