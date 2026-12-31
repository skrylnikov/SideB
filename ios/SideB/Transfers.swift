import Foundation

#if os(iOS)
  import UIKit

  final class TransferDelegate: NSObject, UIApplicationDelegate {
    func application(
      _ application: UIApplication, handleEventsForBackgroundURLSession identifier: String,
      completionHandler: @escaping () -> Void
    ) {
      guard identifier == Transfers.identifier else {
        completionHandler()
        return
      }
      let transfers = Transfers.shared
      transfers.backgroundDone = completionHandler
      Task { @MainActor in
        await Player.shared.attachStoredAccount()
        transfers.activate()
      }
    }
  }
#endif

// The delegate queue is the main queue. A staging file must leave the URLSession
// temporary directory before didFinishDownloadingTo returns.
@MainActor final class Transfers: NSObject, @preconcurrency URLSessionDownloadDelegate {
  static let shared = Transfers()
  static let identifier = "dev.dskr.sideb.downloads.v1"
  struct Job: Codable {
    let key: UUID
    let track: Track
    var wifi: Bool
    let created: Date
    var rate: Int?
    // Jobs saved before 0.9.9 may still have a running M4A task in URLSession.
    var directOpus: Bool?
    var ext: String {
      if directOpus == true { return track.downloadExtension(rate: rate) }
      return rate != nil || track.fileExtension == "opus" ? "m4a" : track.fileExtension
    }
  }
  private let fm = FileManager.default
  private var jobs: [String: Job] = [:]
  #if os(iOS)
    weak var transport: Guest?
    private var torrentJobs: [String: Task<Void, Never>] = [:]
    private var useHTTP = Set<String>()

    func background() {
      for (key, task) in torrentJobs where jobs[key]?.track.fromMesh == false {
        task.cancel()
        useHTTP.insert(key)
        torrentJobs[key] = nil
      }
      pump()
    }
  #endif
  private var active: [String: URLSessionDownloadTask] = [:]
  private var imports: [String: Task<Void, Never>] = [:]
  private var attempts: [String: Int] = [:]
  private var retry: Task<Void, Never>?
  private var delayed = Set<String>()
  private var ready = false
  private var paused = false
  private var store: Offline?
  private var client: API?
  private var rejected = Set<String>()
  private var renewing = false
  private var eventsFinished = false
  var backgroundDone: (() -> Void)?
  var onChange: ((Set<String>, Set<String>) -> Void)?
  var onError: ((String) -> Void)?
  private lazy var session: URLSession = {
    #if os(iOS)
      let config = URLSessionConfiguration.background(withIdentifier: Self.identifier)
      config.sessionSendsLaunchEvents = true
      config.isDiscretionary = false
    #else
      let config = URLSessionConfiguration.ephemeral
    #endif
    config.httpShouldSetCookies = false
    config.httpCookieStorage = nil
    config.httpMaximumConnectionsPerHost = 3
    config.timeoutIntervalForResource = 86400
    return URLSession(configuration: config, delegate: self, delegateQueue: .main)
  }()
  func activate() { _ = session }
  func attach(_ api: API, store: Offline) {
    guard client !== api else { return }
    client = api
    self.store = store
    ready = false
    paused = false
    jobs.removeAll()
    do {
      try store.prepareTransfers()
      for file in try fm.contentsOfDirectory(
        at: store.transfersURL, includingPropertiesForKeys: nil) where file.pathExtension == "json"
      {
        guard let job = try? JSONDecoder().decode(Job.self, from: Data(contentsOf: file)) else {
          onError?("Повреждённая задача загрузки пропущена.")
          continue
        }
        if job.key.uuidString == file.deletingPathExtension().lastPathComponent {
          jobs[job.key.uuidString] = job
        }
      }
    } catch { onError?("Не удалось открыть очередь загрузок. " + error.localizedDescription) }
    notify()
    Task { @MainActor in
      let tasks = await self.session.allTasks
      guard self.client === api else { return }
      for task in tasks {
        guard let key = task.taskDescription, self.jobs[key] != nil,
          let task = task as? URLSessionDownloadTask
        else {
          task.cancel()
          continue
        }
        if self.paused { task.cancel(); continue }
        task.priority = URLSessionTask.lowPriority
        if task.state != .completed { self.active[key] = task }
      }
      self.ready = true
      self.pump()
      self.finishIfReady()
    }
  }
  private func file(_ job: Job, _ ext: String) -> URL {
    store!.transfersURL.appending(path: job.key.uuidString + "." + ext)
  }
  private func notify() {
    onChange?(
      Set(jobs.values.filter { !$0.wifi }.map { $0.track.id }),
      Set(jobs.values.filter { $0.wifi }.map { $0.track.id }))
  }
  func add(_ tracks: [Track], wifi: Bool = false) {
    guard let store else { return }
    var queued = Set(jobs.values.map { $0.track.id })
    do {
      for var t in tracks {
        if store.entries[t.id] != nil {
          try store.pin(t)
          continue
        }
        guard queued.insert(t.id).inserted else {
          // A manual request can use cellular even if the favorite was queued for Wi-Fi.
          if !wifi, let (key, existing) = jobs.first(where: { $0.value.track.id == t.id && $0.value.wifi }) {
            var manual = existing
            manual.wifi = false
            try JSONEncoder().encode(manual).write(to: file(manual, "json"), options: .atomic)
            jobs[key] = manual
            delayed.remove(key)
            active[key]?.cancel()
          }
          continue
        }
        t.recommendation = nil
        let job = Job(
          key: UUID(), track: t, wifi: wifi, created: Date(),
          rate: store.preferences.downloads.rate(adaptive: 160), directOpus: true)
        try JSONEncoder().encode(job).write(to: file(job, "json"), options: .atomic)
        jobs[job.key.uuidString] = job
      }
    } catch { onError?(error.localizedDescription) }
    notify()
    pump()
  }
  func cancel(wifi: Bool? = nil, except keep: Set<String> = []) {
    for (key, job) in jobs where (wifi == nil || job.wifi == wifi) && !keep.contains(job.track.id) {
      active[key]?.cancel()
      imports[key]?.cancel()
      drop(key)
    }
    notify()
    pump()
  }
  func detach() {
    ready = false
    cancel()
    retry?.cancel()
    retry = nil
    client = nil
    store = nil
    renewing = false
    onChange = nil
    onError = nil
  }
  func resume() {
    if paused { rejected.removeAll() }
    paused = false
    notify()
    delayed.removeAll()
    pump()
  }
  func suspend() {
    paused = true
    for task in active.values { task.cancel() }
    #if os(iOS)
      for task in torrentJobs.values { task.cancel() }
      torrentJobs.removeAll()
    #endif
  }
  private func drop(_ key: String) {
    guard let job = jobs.removeValue(forKey: key) else { return }
    #if os(iOS)
      torrentJobs.removeValue(forKey: key)?.cancel()
      useHTTP.remove(key)
    #endif
    active[key] = nil
    imports[key] = nil
    rejected.remove(key)
    attempts[key] = nil
    delayed.remove(key)
    try? fm.removeItem(at: file(job, "json"))
    try? fm.removeItem(at: file(job, job.ext))
  }
  private func pump() {
    guard ready, let api = client, let store else { return }
    let available = jobs.values.sorted { $0.wifi == $1.wifi ? $0.created < $1.created : !$0.wifi }
    for job in available {
      let key = job.key.uuidString
      #if os(iOS)
        guard torrentJobs[key] == nil else { continue }
      #endif
      guard active[key] == nil, imports[key] == nil, !delayed.contains(key) else { continue }
      if store.entries[job.track.id] != nil {
        do {
          try store.pin(job.track)
          drop(key)
          notify()
        } catch { onError?(error.localizedDescription) }
        continue
      }
      let staged = file(job, job.ext)
      if fm.fileExists(atPath: staged.path) {
        imports[key] = Task {
          do {
            try await store.save(
              job.track, api: api, taste: store.journal.localProfile.taste[job.track.key], staged: staged,
              stagedRate: job.rate)
          } catch {
            guard !Task.isCancelled else { return }
            self.onError?(
              "Не удалось сохранить «" + job.track.title + "». " + error.localizedDescription)
          }
          guard !Task.isCancelled, self.client === api else { return }
          self.drop(key)
          self.notify()
          self.pump()
          self.finishIfReady()
          await store.fillCover(job.track, api: api, wifiOnly: job.wifi)
        }
        continue
      }
      guard !paused, !renewing, active.count < 16 else { continue }
      #if os(iOS)
        // URLSession enforces Wi-Fi-only rules and survives suspension.
        if let transport, job.directOpus == true, !useHTTP.contains(key),
          (job.track.fromMesh || (!job.wifi && UIApplication.shared.applicationState == .active)),
          transport.canFetch(job.track, rate: job.rate) {
          guard torrentJobs.count < 2 else { continue }
          torrentJobs[key] = Task {
            do {
              let result = try await transport.file(job.track, rate: job.rate, adaptive: false)
              try Task.checkCancellation()
              try fm.linkItem(at: result.url, to: staged)
              transport.imported(result.url)
            } catch {
              guard !Task.isCancelled else { return }
              if job.track.fromMesh {
                onError?(error.localizedDescription)
                drop(key)
                notify()
              } else { useHTTP.insert(key) }
            }
            torrentJobs[key] = nil
            pump()
          }
          continue
        }
        if job.track.fromMesh {
          onError?("Для загрузки «" + job.track.title + "» включите SiftMesh.")
          drop(key)
          notify()
          continue
        }
      #endif
      do {
        let task = session.downloadTask(
          with: try api.transferRequest(job.track, wifiOnly: job.wifi, opus: job.rate, legacy: job.directOpus != true))
        task.priority = URLSessionTask.lowPriority
        task.taskDescription = key
        active[key] = task
        task.resume()
      } catch {
        paused = true
        onError?(error.localizedDescription)
      }
    }
  }
  func urlSession(
    _ session: URLSession, downloadTask: URLSessionDownloadTask,
    didFinishDownloadingTo location: URL
  ) {
    guard let key = downloadTask.taskDescription, let job = jobs[key],
      let response = downloadTask.response as? HTTPURLResponse, response.statusCode == 200,
      response.url == downloadTask.originalRequest?.url
    else { return }
    let dest = file(job, job.ext)
    if fm.fileExists(atPath: dest.path) { return }
    do { try fm.moveItem(at: location, to: dest) } catch { onError?(error.localizedDescription) }
  }
  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    guard let key = task.taskDescription, let job = jobs[key], let api = client else { return }
    active[key] = nil
    let code = (task.response as? HTTPURLResponse)?.statusCode
    if (error as? URLError)?.code == .cancelled {
      pump()
      return
    }
    if code == 401 {
      if !rejected.insert(key).inserted {
        paused = true
        api.expired?()
        onError?(APIError.expired.localizedDescription)
        return
      }
      if !renewing && !paused {
        renewing = true
        let cookie = task.originalRequest?.value(forHTTPHeaderField: "Cookie")
        Task {
          defer {
            if self.client === api {
              self.renewing = false
              self.pump()
              self.finishIfReady()
            }
          }
          do {
            if cookie == nil || cookie == "sideb=" + (api.token ?? "") {
              try await api.renew(rejected: api.token)
            }
          } catch {
            guard self.client === api else { return }
            self.paused = true
            self.onError?(error.localizedDescription)
          }
        }
      }
    } else if error != nil || code != 200
      || !fm.fileExists(atPath: file(job, job.ext).path)
    {
      try? fm.removeItem(at: file(job, job.ext))
      if (error is URLError || (code ?? 0) >= 500) && attempts[key, default: 0] < 3 {
        attempts[key, default: 0] += 1
        delayed.insert(key)
        if retry == nil {
          retry = Task {
            try? await Task.sleep(for: .seconds(20))
            guard !Task.isCancelled else { return }
            self.retry = nil
            self.delayed.removeAll()
            self.pump()
          }
        }
      } else {
        drop(key)
        notify()
        onError?("Не удалось скачать «" + job.track.title + "».")
      }
    }
    pump()
  }
  #if os(iOS)
    func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
      eventsFinished = true
      finishIfReady()
    }
  #endif
  private func finishIfReady() {
    guard eventsFinished, ready || client == nil, imports.isEmpty, !renewing else { return }
    eventsFinished = false
    let done = backgroundDone
    backgroundDone = nil
    done?()
  }
}
