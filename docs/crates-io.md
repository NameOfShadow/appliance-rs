# Публикация CLI на crates.io

Пакет называется `appliance-cli`, исполняемый файл — `appliance`.
Cargo устанавливает CLI; при первом создании проекта CLI загружает SDK,
готовые ядра и BusyBox из GitHub Releases соответствующей версии.

## Установка пользователем

После первой публикации crate:

```sh
cargo install appliance-cli --locked
appliance new my-app
cd my-app
appliance doctor --build
appliance build
appliance run --provider virtualbox
```

Установка из уже опубликованного GitHub tag доступна независимо от crates.io:

```sh
cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v0.1.1 --locked appliance-cli
```

Пользователь не задаёт APPLIANCE_BACKEND и не устанавливает backend вручную.
CLI сохраняет его в управляемом кэше и фиксирует checksum в appliance.toml.
SDK подключается автоматически через .appliance/sdk.

Для сборки нужны host tools из README. Rust/musl target устанавливается через
rustup при необходимости; Nix автоматически предоставляет инструменты создания
ISO, если они отсутствуют в PATH. VirtualBox или QEMU устанавливается на хосте.

## Проверка пакета перед публикацией

```sh
./scripts/dev/check.sh
./scripts/dev/check-cargo-install.sh
```

Вторая команда создаёт и проверяет .crate, распаковывает его вне репозитория,
устанавливает CLI через cargo install в отдельный prefix и удаляет распакованные
исходники. Установленный binary проверяется после удаления исходников. Скрипт
выводит команду standalone-проверки с новым кэшем и публичным backend.
Эта проверка также выполняется при сборке релизных пакетов в CI.

В .crate входят CLI sources, встроенный archive helper, default registry,
Cargo metadata, README и MIT LICENSE. CLI не имеет path dependency на SDK;
для установки appliance-cli публикация SDK на crates.io не требуется.

## Первый выпуск

1. Войти на [crates.io](https://crates.io/) и подтвердить email в настройках.
2. Проверить доступность имени appliance-cli и создать API token для публикации.
   Для crates.io нужен отдельный token, GitHub PAT его не заменяет.
3. Сначала опубликовать GitHub Release с backend.tar.gz/backend.sha256 той же
   версии, что указана в crates/appliance-cli/Cargo.toml. Пользователь сразу после
   cargo install должен иметь возможность скачать этот backend.
4. Закоммитить подготовленные файлы, затем выполнить:

```sh
cargo login
cargo publish --locked --dry-run -p appliance-cli
cargo publish --locked -p appliance-cli
```

Token вводится в prompt cargo login; не добавлять его в команду, репозиторий
или сообщения. Cargo проверит право публикации и доступность имени.
GitHub Release и git push сами по себе не публикуют пакет на crates.io.

После успешной публикации проверить установку по имени из новой папки:

```sh
cargo install appliance-cli --version 0.1.1 --locked
appliance --version
```

Следующие версии публикуются тем же порядком: совпадающие CLI/backend версии,
успешный CI, GitHub Release, затем cargo publish. Опубликованный crate нельзя
заменить другим содержимым с тем же номером версии.
