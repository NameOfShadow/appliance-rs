# Локальная платформа и её кэш

Версия платформы — 0.1.0. В CLI задан GitHub Releases registry репозитория
NameOfShadow/appliance-rs. Публикация из этой рабочей копии не выполнялась;
до публикации draft использовать локальный архив. Процесс: [releasing.md](releasing.md).

## Обычный сценарий

```sh
cargo install --path crates/appliance-cli --force
appliance new my-app
cd my-app
appliance build
appliance run
```

При первом `new` CLI получает опубликованный backend и устанавливает его в кэш.
До публикации установить локальный архив командой `backend install` либо
использовать APPLIANCE_BACKEND для разработки из checkout. Следующие проекты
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
backend = "cache:0.1.0"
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
<base>/0.1.0/backend.tar.gz
<base>/0.1.0/backend.sha256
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
