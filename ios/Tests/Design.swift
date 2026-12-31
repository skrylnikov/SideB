import Foundation

@main
struct DesignTests {
  static func main() throws {
    let today = Date(timeIntervalSince1970: 1_800_000_000)
    func listen(_ daysAgo: Int, _ artist: String) -> Listen {
      let date = Calendar.current.date(byAdding: .day, value: -daysAgo, to: today)!
      return Listen(
        at: Int(date.timeIntervalSince1970 * 1000), seconds: 61,
        artist: artist, album: "Album", title: "Track", genre: " Indie ", year: "2012-01-01")
    }
    let events = [listen(0, "A"), listen(6, "B"), listen(7, "A"), listen(-1, "C")]
    let s = ListeningStats.report(events, period: 7, today: today)
    precondition(s.count == 2 && s.days.count == 2 && s.seconds == 122)
    precondition(s.earlier == ["A": 1] && s.discoveries == 1)
    precondition(s.genres == ["Indie": 2] && s.decades == ["2010-е": 2])
    precondition(ListeningStats.report(events, period: 0, today: today).count == 3)

    let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: file) }
    try "[offset:+250]\n[01:10.00][00:02.5] Тест\n[00:04]\n[00:62]bad".write(
      to: file, atomically: true, encoding: .utf8)
    let lines = try LyricLine.load(file)
    precondition(lines.map { $0.at } == [2.25, 3.75, 69.75])
    precondition(lines.map { $0.words } == ["Тест", "", "Тест"])
    print("ListeningStats and LRC passed")
  }
}
