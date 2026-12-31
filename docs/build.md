# Сборка и проверки

Все команды выполняются из корня SideB, если не указано другое. Для запуска сервера и веб-плеера достаточно одной копии SideB. Сборка Bridge, iOS и полного пакета для Mac использует соседний репозиторий SiftMesh.

## Сервер и веб

На Ubuntu 24.04 установите системные зависимости. На macOS установите Xcode с Command Line Tools и аналогичные пакеты через Homebrew.

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config cmake clang openssl ffmpeg libjxl-tools libchromaprint-tools python3-numpy
```

Установите rustup и Node.js 24. В блоке ниже версия rustup toolchain действует в текущем терминале. Перед сборкой клиента Mac снимите переменную `RUSTUP_TOOLCHAIN`, чтобы работал его собственный `rust-toolchain.toml`.

```sh
rustup toolchain install 1.95.0 --profile minimal --component rustfmt,clippy
export RUSTUP_TOOLCHAIN=1.95.0
rustup target add wasm32-unknown-unknown
npm install -g pnpm@12.0.0-rc.8
pnpm --dir web install --frozen-lockfile
pnpm --dir web run build
cargo build --locked
```

Сборка веба сначала компилирует `crates/recommendations` в WebAssembly, затем проверяет TypeScript и создаёт `web/dist`. Запускайте сервер из корня, где ему доступны эта папка и скрипты `research/`. Для запуска и первого входа см. [README](../README.md).

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace -- --test-threads=1
(cd web && node --test ./*.test.mjs)
pnpm --dir web exec playwright install chromium
python3 tests/smoke.py
python3 tests/enrichment.py
python3 tests/audio_index.py
```

На Linux с чистой системой используйте `playwright install --with-deps chromium`. Проверки создают временную медиатеку и открывают порты на loopback. Укажите `SIDEB_INDEX_PYTHON`, если NumPy установлен в отдельном окружении. Для этих тестов не нужны пользовательские пароли, веса CLAP, внешний трекер или открытый DHT.

## Совместимая версия SiftMesh

Ревизия хранится в [CI](../.github/workflows/ci.yml) в переменной `SIFTMESH_REV`. Для новой рабочей копии выполните

```sh
git clone https://github.com/skrylnikov/SiftMesh.git ../SiftMesh
rev=$(awk '/^  SIFTMESH_REV:/ {print $2}' .github/workflows/ci.yml)
git -C ../SiftMesh switch --detach "$rev"
```

Если соседняя рабочая копия уже существует, сначала сверьте `git -C ../SiftMesh status -sb` и `git -C ../SiftMesh rev-parse HEAD`. Локальные изменения в этой папке влияют на результат. Для обновления сначала опубликуйте совместимый коммит SiftMesh, затем поменяйте SHA в workflow и проверьте все задания.

## Отдельные сборки

- **[Metadata Bridge](../bridge/README.md)**. Выполните локальную проверку из инструкции Bridge. Для Docker нужен BuildKit с дополнительным контекстом `mesh=../SiftMesh`.
- **[iPhone, Apple Watch и виджет](../ios/README.md#сборка-на-устройстве)**. На Mac с Xcode, iOS SDK и watchOS SDK выполните команды ниже. Для установки на устройство задайте `DEVELOPMENT_TEAM` и `SIDEB_BUNDLE_ID` в `ios/Local.xcconfig`. Идентификаторы расширений наследуют общий префикс.
- **[Mac](../desktop/README.md)**. Нужен Apple Silicon. Для упаковки используются два бинарника SiftMesh, инструменты обработки аудио и изображений и переносимый Python. Команды ниже рассчитаны на свежую копию.

### iOS без подписи

```sh
rustup target add aarch64-apple-ios
bash ios/build-opus.sh
bash ios/build-guest.sh iphoneos
xcodebuild -project ios/SideB.xcodeproj -scheme SideB -configuration Release \
  -destination 'generic/platform=iOS' -derivedDataPath ios/.build/DerivedData CODE_SIGNING_ALLOWED=NO build
```

### macOS с локальной подписью

```sh
unset RUSTUP_TOOLCHAIN
brew install ffmpeg jpeg-xl chromaprint uv
uv venv --managed-python --python 3.11 .venv-index
uv pip install --python .venv-index/bin/python numpy==2.4.6
cargo build --release --locked --manifest-path ../SiftMesh/Cargo.toml --bin siftmesh-node --bin siftmesh-library
(cd desktop && cargo test --locked)
bash desktop/macos.sh
python3 tests/local_core.py
```

## GitHub Actions

[Workflow](../.github/workflows/ci.yml) запускается при push (кроме тегов публикации Desktop), pull request и вручную. Доступ к репозиторию только на чтение. Для сборки не нужны секреты.

| Задание | Что проверяет | Артефакт запуска |
| --- | --- | --- |
| server | Состав Git, Gitleaks, rustfmt, Clippy, Rust, WASM, TypeScript, тесты Node, Chromium, метаданные и DSP | web |
| mesh | Bridge, mesh-client, Guest, локальная сеть, перезапуск и восстановление | — |
| images | Compose, оба Dockerfile, вход в сервер и создание временного ключа Bridge | — |
| ios | Сборка Release для устройства, наличие Watch и виджета | ios-unsigned |
| macos | Тесты Desktop и Sparkle, Release с локальной подписью, запуск ядра, DMG, ZIP и SHA-256 | macos-adhoc |

Образы остаются на временном runner. Архивы Apple предназначены для проверки сборки. Установка на iPhone требует подписи, распространение Mac-приложения требует Developer ID и нотариализации. CI не загружает версии в TestFlight, не публикует контейнеры и не обращается к домашнему кластеру.

## Перед публикацией

1. Проверьте `git status --short`, `git diff --cached --stat` и `git ls-files -ci --exclude-standard`. Последняя команда должна вернуть пустой список. В первый коммит должны войти все Cargo.lock, pnpm-lock.yaml, патч декодера, исходники Xcode и тексты лицензий зависимостей.
2. Проверьте содержимое индекса до отправки. Локальные ключи, пароли, каталоги с музыкой, адреса частных серверов, настройки подписи и дампы баз должны остаться на машине. Проверка в Actions выполняется уже после отправки коммита.
3. Проверьте условия распространения кода и сторонних компонентов перед выпуском бинарников. Этот проект не задаёт лицензию на собственный код автоматически.
4. Для релиза дождитесь всех пяти заданий на конкретном коммите. Отдельно проверьте установку, вход, воспроизведение и восстановление очереди на нужных устройствах.

## Выпуск SideB Desktop

Подготовьте зависимости из раздела macOS. Запускайте команды из корня SideB. Для проверки без сертификата выполните `bash desktop/dist-macos.sh preview`. Тот же сценарий запускает CI. Результат лежит в `desktop/target/dist/SideB-<версия>-macos-arm64-local/`.

1. Обновите версию в `desktop/Cargo.toml`, `desktop/Cargo.lock` и `CFBundleShortVersionString` в `desktop/Info.plist`. Увеличьте целое `CFBundleVersion` при каждом выпуске. Отправьте изменения в main.
2. На Mac с Developer ID Application и профилем `xcrun notarytool` используйте чистые копии SideB и SiftMesh. Версия SiftMesh закреплена в CI. Для обновлений нужен ключ Sparkle из Связки ключей с учётной записью `dev.dskr.sideb.desktop`. Открытая часть закреплена в скрипте. На другом Mac восстановите тот же ключ из защищённой резервной копии. Закрытые ключи и пароли не нужны в Actions.
3. Соберите стабильные файлы. Подставьте имя сертификата из `security find-identity -v -p codesigning` и имя существующего профиля.

```sh
export SIDEB_IDENTITY='Developer ID Application: NAME (TEAMID)'
export SIDEB_NOTARY_PROFILE='PROFILE'
bash desktop/dist-macos.sh signed
```

Сценарий проверяет встроенное ядро на временной библиотеке, подписывает вложенные компоненты, отправляет приложение и DMG на нотарификацию Apple и прикрепляет билеты. Проверьте DMG из `desktop/target/dist/SideB-<версия>-macos-arm64/` и минимальную версию macOS в `appcast.xml`.

4. После успешного CI на этом же коммите выполните `bash desktop/publish.sh` с авторизованным GitHub CLI. Команда публикует ZIP, DMG и SHA-256 в `desktop-v<версия>`, скачивает их для побайтового сравнения и только затем публикует [ленту обновлений](https://github.com/skrylnikov/SideB/releases/download/desktop-updates/appcast.xml). Оставляйте URL ленты постоянным. Если загрузка прервалась после создания релиза, сверьте опубликованные файлы с локальными перед заменой ленты. Не заменяйте архив уже выпущенной версии.
