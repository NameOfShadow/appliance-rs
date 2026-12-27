# Локальная платформа и её кэш

Версия платформы в исходниках — 0.2.0. В CLI задан GitHub Releases registry репозитория
NameOfShadow/appliance-rs. CLI и backend доступны в
[GitHub Releases](https://github.com/NameOfShadow/appliance-rs/releases).
Процесс выпуска: [releasing.md](releasing.md).

## Обычный сценарий

```sh
appliance new my-app
cd my-app
appliance build
appliance run
```

При первом `new` CLI получает опубликованный backend и устанавливает его в кэш.
Установка CLI описана в [README](../README.md#installation). Для offline-установки
использовать `backend install`, для разработки из checkout — APPLIANCE_BACKEND.
Следующие проекты
используют готовый кэш. Сам исполняемый файл CLI не содержит ядро или BusyBox.

`APPLIANCE_BACKEND=/path/to/checkout` — явный режим разработки: проект использует
указанный каталог с живыми исходниками. Корневой launcher `./appliance` выбирает
этот режим. Установленный `appliance` по умолчанию использует управляемый кэш.

Кэш расположен в `$XDG_CACHE_HOME/appliance` либо `$HOME/.cache/appliance`.
`APPLIANCE_CACHE_DIR=/absolute/path` переопределяет его для тестов/локальной среды.
Структура установленных платформ: `backends/<version>/<sha256>/`.
Несколько снимков одной разрабатываемой версии могут сосуществовать.

## Переносимый проект

В новом проекте SDK подключён как:

```toml
[dependencies]
appliance-sdk = { path = ".appliance/sdk" }
```

CLI создаёт `.appliance/sdk` как ссылку на SDK выбранной платформы. Этот каталог
игнорируется Git. В `appliance.toml` зафиксированы версия и digest пакета:

```toml
backend = "cache:0.2.0"
backend-sha256 = "<64 hex characters>"
```

После клонирования/перемещения проекта:

```sh
appliance prepare
```

Команда восстанавливает backend и SDK link. `build` делает это автоматически.
На другой машине нужен тот же архив платформы в кэше или доступ к настроенному
registry с этой версией. Абсолютный путь автора проекта в Cargo.toml не хранится.
Старые проекты с локальным `backend = "/path"` продолжают поддерживаться;
CLI не переписывает их зависимости автоматически.

После переноса уже собранного проекта CLI обновляет Cargo outputs, чтобы builder
не использовал старый `CARGO_MANIFEST_DIR`. Для этого путь проекта сохраняется
в `target/.appliance-project-root`. ISO и data disk в `.appliance/` сохраняются.
В выпущенном CLI 0.1.0 это обновление ещё не автоматическое: после переноса
старого проекта выполнить `cargo clean --target-dir target` перед сборкой.

## Проверка самостоятельного CLI

После публикации 0.2.0 проверить установленный пакет можно так:

```sh
./scripts/dev/check-standalone.sh 0.2.0
```

После публикации backend 0.2.0 проверить собранный CLI можно так:

```sh
cargo build --locked --release -p appliance-cli --target x86_64-unknown-linux-musl
./scripts/dev/check-standalone.sh 0.2.0 build/cargo/x86_64-unknown-linux-musl/release/appliance
```

Скрипт работает в отдельной временной папке, очищает переменные режима разработки
и использует новый пустой кэш. В обычном режиме скачивает CLI с Releases и
проверяет checksum, затем CLI сам получает backend из встроенного registry.
Проверяются SHA pin, SDK link, сборка ISO, восстановление SDK после переноса
проекта и повторная сборка с недоступным registry. На CLI 0.1.0 последний шаг
может выявить описанную выше ошибку с закэшированным builder; исправленный CLI
пересобирает его автоматически. В конце выводятся пути проекта, лога и команда
установки проверенного binary под именем `appliance`. VM не запускается.

Для сборки нужны Rust/musl target и host image tools; `doctor` показывает
зависимости. Backend содержит готовые ядра и BusyBox; checkout платформы для
работы установленного CLI не требуется.

## Локальный пакет

Из checkout:

```sh
./appliance backend pack /absolute/path/backend.tar.gz
appliance backend install /absolute/path/backend.tar.gz
appliance backend list
```

Рядом создаётся `backend.sha256`. Архив содержит source/backend recipes, SDK,
шаблоны, проверенные готовые ядра и BusyBox. Исходное дерево Linux и Cargo outputs
в пакет не включаются. Для нового kernel profile без совместимого кэша нужен
source checkout с Linux sources.

`backend install` выбирает установленный пакет для новых проектов. Существующий
проект продолжает использовать свой SHA-256 pin. Можно проверить заранее
известный digest явно: `backend install FILE --sha256 HASH`.

Архивы детерминированы: порядок, права и временные метки нормализованы.
Установка ограничивает размер и количество файлов, отклоняет path traversal,
symlinks, hardlinks, devices, sparse files и повторные пути. Готовый каталог
становится доступен после проверки и атомарного перемещения из staging.
Параллельные установки одного пакета сериализуются lock-файлом.

## GitHub Releases registry

Поддерживается layout registry:

```text
<base>/0.2.0/backend.tar.gz
<base>/0.2.0/backend.sha256
```

Для локального каталога: `APPLIANCE_REGISTRY=/path/to/releases`.
Для удалённого источника — HTTPS base URL. CLI использует curl, проверяет checksum
и SHA-256 pin проекта. Отсутствие нужного backend вызывает загрузку, наличие
совместимого установленного пакета позволяет работать offline.

В `crates/appliance-cli/src/default-registry.txt` задан
`https://github.com/NameOfShadow/appliance-rs/releases/download/v{version}`.
Маркер `{version}` подставляется без добавления отдельного каталога версии.
Обычный HTTPS base URL без маркера сохраняет layout `<base>/<version>/<file>`.
Локальный registry тоже сохраняет прежний layout.
`APPLIANCE_DEFAULT_REGISTRY` переопределяет URL при сборке CLI;
`APPLIANCE_REGISTRY` — во время запуска. Draft release недоступен анонимному CLI.

Registry должен принадлежать доверенному издателю: backend содержит выполняемые
сценарии. HTTPS и SHA-256 обеспечивают проверку источника/целостности в этой модели;
отдельная подпись пакетов backend и registry доверенных ключей ещё не реализованы.
Это не меняет существующие подписи локальных ISO releases через OpenSSL.

## Вес

Локальный замер подготовки 0.1.0: статический musl CLI около 669 KiB;
backend с четырьмя GCC kernel profiles около 11.6 MiB до добавления генерируемых
Rust/musl notices. Фактические размеры опубликованной сборки записаны в release.json;
они зависят от toolchain, notices и набора kernel images.

Распакованный backend и общий Cargo cache backend занимают дополнительное место.
Rust toolchain, Nix dependencies, Cargo outputs проекта, ISO и data disk учитываются
отдельно. Их размер нельзя приравнивать к размеру самого CLI.
