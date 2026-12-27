# Работа с самостоятельным CLI

Установка без ручного клонирования репозитория:

```sh
cargo install --git https://github.com/NameOfShadow/appliance-rs.git --tag v0.2.0 --locked appliance-cli
appliance new my-app
cd my-app
appliance build
appliance run
```

Исходный тег GitHub v0.1.1 предшествует добавлению команды export.
Порядок публикации:
[crates-io.md](crates-io.md).

Установить из текущего checkout:

```sh
cargo install --path crates/appliance-cli
APPLIANCE_BACKEND="$PWD" appliance new my-app
cd my-app
appliance doctor
appliance build
appliance run --provider virtualbox
```

Для разработки без установки можно вызвать корневой launcher по абсолютному
пути из папки VA. Он запустит Rust CLI в текущей папке. Обслуживание самого
checkout по-прежнему доступно через `./appliance build iso`, `vm create` и т. п.

CLI использует версионируемый backend в пользовательском кэше. По умолчанию
он получает backend из GitHub Releases NameOfShadow/appliance-rs. Для offline-работы
установить локальный архив; APPLIANCE_BACKEND выбирает checkout для разработки.
Новые проекты фиксируют SHA-256 и подключают SDK через
генерируемую .appliance/sdk. Подробности и локальная установка пакетов:
[backend-cache.md](backend-cache.md).
Пример выше явно использует checkout для разработки. Для переносимых проектов
установить backend archive в кэш и вызывать `appliance new` без APPLIANCE_BACKEND.

## Проект и шаблоны

```sh
appliance new my-router --template router
appliance new my-firewall ../my-firewall --template firewall
```

Шаблоны router/firewall задают WAN DHCP на eth0, LAN 192.168.20.1/24 на eth1
и соответствующий профиль ядра с двумя адаптерами. В VirtualBox второй NIC
подключён к внутренней сети с именем VA-lan2; QEMU создаёт отдельный user network.
Это заготовки: forwarding, firewall rules и пользовательские службы автор
настраивает отдельно.
Они не являются готовым маршрутизатором или NGFW.

`src/bin/build-spec.rs` задаёт файлы, команды, сеть и службы через SDK;
`assets/` содержит файлы приложения. CLI собирает host builder отдельно от
гостевых программ. Проект не должен помещать свои файлы в crates платформы.

В манифесте v1 поддерживается ограниченное подмножество TOML: `format` — целое
число, остальные значения — простые строки в двойных кавычках без escape-последовательностей.
Таблицы, массивы и неизвестные ключи отклоняются. Например:

```toml
format = 1
name = "my-app"
platform = "0.2.0"
backend = "/path/to/appliance-rs"
builder = "build-spec"
binaries = "appliance-hello,worker"
target = "x86_64-unknown-linux-musl"
kernel = "auto"
profile = "minimal"
memory = "256"
cpus = "2"
adapters = "1"
```

`binaries` перечисляет гостевые Cargo bin targets через запятую. Пустая строка
разрешена для проектов с готовыми/C-программами, которые устанавливает builder. Они должны
быть установлены builder через CommandSpec или RootfsFile. `kernel` может быть
путём к готовому bzImage относительно проекта. При `auto` CLI использует
проверенный кэш с возможностями выбранного профиля или собирает ядро из backend source tree.
Профиль задаёт обязательные возможности: совместимый кэш может содержать
дополнительные функции. Для точной сборки выбранного профиля используйте
--rebuild-kernel. Это позволяет новому VA использовать готовое совместимое
ядро из bundle без повторной компиляции.
`fragment = "kernel-extra.config"` подключает дополнительный Kconfig fragment.
Изменения фрагментов проверяются после olddefconfig. Конфликт с обязательными
параметрами профиля приводит к ошибке. Опциональный zero-copy fragment находится
в `config/kernel/zerocopy.config` backend; его возможности зависят от драйвера.

Для пересборки ядра с изменёнными исходниками используйте
`appliance build --rebuild-kernel`. Обычная сборка может повторно использовать
ядро с проверенным checksum и подходящей конфигурацией. Source tree ядра общий
для backend; mutation сериализована flock. При смене профиля конфигурация
обновляется, make повторно использует совместимые объекты.

## Артефакты и запуск

Каждый проект хранит rootfs, initramfs, ISO и VM в `.appliance/`, Cargo output —
в `target/`. Параллельная сборка одного проекта блокируется build.lock.
После аварии процесса stale lock удаляют вручную, убедившись, что сборка завершена.

- `appliance build` собирает `.appliance/image.iso`, SHA-256 и снимок манифеста.
- `appliance run` запускает VirtualBox; первый запуск создаёт VM и data disk.
- `appliance run --recreate` пересоздаёт VM с сохранением data disk.
  После выключения VirtualBox может ещё освобождать frontend session lock;
  снятие регистрации повторяется до 10 секунд только при ошибке блокировки.
  Другие ошибки прерывают пересоздание, файлы VM сохраняются.
- `appliance run --provider qemu` загружает тот же ISO с NAT и отдельным raw data disk.
- `appliance stop` посылает ACPI shutdown и ждёт до 10 секунд; при отсутствии ответа
  сообщает о переходе к принудительному power-off и проверяет итоговое состояние.
  `--timeout SECONDS` меняет ожидание, `--force` выключает сразу.
- `appliance remove` удаляет VirtualBox VM, сохраняя data disk.

VirtualBox использует `.appliance/data.vdi`, QEMU — `.appliance/qemu-data.raw`;
это отдельные диски. `QEMU=/path/to/qemu-system-x86_64` выбирает QEMU executable.
Старые scripts остаются checkout backend; флаги VM не пересылаются произвольно
через CLI. На этом этапе CLI не управляет фоновым QEMU процессом через stop/remove.

Гостевые команды проверяются на x86_64 ELF или доступный script interpreter.
Для динамического ELF проверяется loader; полный граф shared library dependencies
ещё нужно предоставить самостоятельно. Предпочтительный стартовый target — musl.

## Локальные версии образов

```sh
appliance release baseline
# изменить приложение и собрать новый образ
appliance release candidate
appliance activate baseline
appliance run --recreate
```

`release` сохраняет копию ISO и манифеста; `activate` проверяет checksum и
атомарно меняет активный ISO. Данные гостя сохраняются. Перед активацией
существующая VirtualBox VM проекта должна быть выключена. Это переключение
образа на машине разработчика. Обновление установленного гостя, A/B boot,
миграции схем данных и откат данных ещё не реализованы. SHA-256 обнаруживает
повреждение, но не подтверждает подлинность издателя.

## Перенос локального backend

```sh
appliance backend export /path/to/backend-bundle
APPLIANCE_BACKEND=/path/to/backend-bundle appliance new another-app
```

Экспорт включает Rust-код, SDK, шаблоны, scripts, конфиги, BusyBox и доступные
kernel images с sidecars. Source tree Linux не копируется. В таком backend
работают профили с подходящими заранее собранными ядрами; новый профиль или
дополнительные возможности требуют source checkout. Host tools (Cargo, GRUB,
xorriso и др.) остаются зависимостями компьютера сборки. doctor учитывает
автоматическое предоставление image tools через Nix; --run проверяет запуск,
--build — сборку. Отсутствие grub/xorriso в PATH при доступном Nix не считается
ошибкой. Принудительный power-off может потерять незаписанные данные; гостевая
команда poweroff использует graceful shutdown PID 1.

## Подписи локальных релизов

```sh
appliance release candidate --sign-key /path/to/private.pem
appliance activate candidate --verify-key /path/to/trusted-public.pem
```

Подпись выполняет установленный OpenSSL через pkeyutl. Подписываются имя релиза,
версия платформы и хеши ISO и манифеста. При явно заданном verify-key неверная
или отсутствующая подпись останавливает активацию до изменения активного образа.
Ключ доверия передаёт автор; загрузки ключей или доверия к произвольному издателю
по умолчанию нет. Без verify-key activate остаётся инструментом для локальных
доверенных образов с проверкой SHA-256. Это подписи release artifacts на host,
а не secure boot гостевой ОС.

## Экспорт образов

После изменения исходников или параметров заново выполните сборку.

```sh
appliance build
appliance export my-app.iso
appliance export my-app.ova
```

Команда сохраняет последнюю сборку в новый файл. Каталог должен существовать
и поддерживать жёсткие ссылки. Для ISO VirtualBox не нужен. Для OVA нужны
VBoxManage (проверено на VirtualBox 7.2), mke2fs или Nix и backend проекта.
CLI создаёт отдельную выключенную VM с параметрами проекта, загрузочным ISO
и чистым диском ext4 размером 1 ГиБ. После экспорта CLI снимает временную VM
с регистрации. Данные рабочей VM в OVA не входят. При импорте на тот же хост
выберите свободное имя VM.
