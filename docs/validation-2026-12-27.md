# Проверки 27 декабря 2026

## Автоматические проверки

- `cargo test --workspace`: 17 тестов прошли (7 project/VM CLI, 3 backend cache и 7 SDK).
- `cargo clippy --workspace --all-targets -- -D warnings`: без предупреждений.
- Rust formatting, shell syntax и Python syntax: прошли.
- Проверены шаблоны, несовместимый/дублированный манифест, отказ перезаписывать
  проект, сохранение data disk при пересоздании VM и второй NIC через mock VBoxManage.
- Проверены подпись OpenSSL и отказ активировать образ с испорченной подписью,
  checksum и восстановление локального образа без изменения data disk.
- Проверены roundtrip service options, зависимости/циклы, persistent paths,
  миграции, ELF architecture/interpreter и sendfile offset/short transfer.

## Ядро

Собрано ядро `dist/appliance-linux-7.3.11-firewall-bzImage`, 3,159,040 байт.
Итоговая конфигурация сохранена рядом в `.config`, checksum — в `.sha256`.
Включены Unix sockets, MULTIUSER, futex, epoll, eventfd/timerfd/signalfd,
POSIX timers, file locking, inotify, TMPFS/SHMEM и firewall capabilities.

Фрагменты minimal, network, firewall, storage и zerocopy прошли отдельную
проверку разрешения Kconfig. Полностью собран и загружен firewall-профиль;
отдельная загрузка storage/network профилей этой проверкой не подтверждается.

## QEMU runtime

Выполнена команда из корня:

```sh
QEMU=/path/to/qemu-system-x86_64 python3 tools/check-qemu.py \
  --project examples/runtime-check \
  --kernel dist/appliance-linux-7.3.11-firewall-bzImage
```

Две загрузки на TCG, 2 vCPU, 256 MiB RAM и свежем ext4 disk подтвердили:

- DHCP/default route/DNS и loopback UP.
- Локальное TCP-соединение, std threads, epoll/timerfd/eventfd.
- UID и GID 65534 у непривилегированной службы.
- Зависимость от успешной once-службы, env с пробелами, cwd и log file.
- Service control start/stop/restart, в том числе повторный запуск once-службы.
- Readiness timeout с завершением неподготовленной службы.
- SIGKILL после таймаута SIGTERM у специально неподчиняющейся службы.
- Начальное заполнение persistent directory и сохранение файла после перезапуска.
- Успешная миграция данных выполнилась один раз за две загрузки.
- Обычный poweroff завершил службы и выключил VM.

Отдельный прогон с зависшей миграцией подтвердил её таймаут, вход в rescue,
отсутствие запуска application services и отсутствие маркера успешной миграции.
После этого rescue-консоль смогла штатно выключить VM.

Serial log: `examples/runtime-check/.appliance/qemu-check.log`.
Наблюдавшийся запуск консоли: 1.51 с и 1.39 с от начала загрузки ядра.
Это два функциональных прогона, не статистический benchmark загрузки.

ISO: `examples/runtime-check/.appliance/image.iso`, 14,630,912 байт;
initramfs: 817,929 байт. Этот пример содержит намеренно проблемные службы
для проверки timeout/kill и не предназначен как пользовательский продукт.

Отдельно проверен реальный `appliance run --provider qemu`: извлечение boot files
из ISO, serial-консоль, service control и graceful poweroff. Извлечение позволяет
сохранить графическую консоль universal ISO для VirtualBox и serial для QEMU.
Реальный VirtualBox с новым ядром в этой среде не запускался; его orchestration
проверен mock-тестом, предыдущую версию пользователь проверил вручную.

## Backend и CLI

- CLI установлен через cargo install из экспортированного backend.
- Установленный CLI создал проект без исходного checkout; backend выбрался
  относительно установленного из bundle crate, doctor прошёл с доступными tools.
- Отдельный проект собрал ISO с экспортированным backend без Linux source tree.
  Совместимое кэшированное ядро прошло checksum и capability verification;
  повторная компиляция ядра не потребовалась.

## Примитив zero-copy

В дополнительной QEMU-проверке приложение сравнило 32 MiB file-to-Unix-socket
через buffered I/O и sendfile и проверило содержимое всех полученных данных.
Один замер: buffered 137.546 ms / 232.4 MiB/s; sendfile 132.213 ms / 242.0 MiB/s.
Это локальный пример на TCG; по одному замеру нельзя утверждать устойчивое
ускорение. Он не измеряет NIC, packet loss, AF_XDP или NGFW throughput.
AF_XDP/UMEM packet engine и zero-copy режим конкретного драйвера ещё не проверены.

## Локальный backend cache и исправления CLI

Новые проверки подтвердили детерминированность пакетов, восстановление SDK
после переноса проекта и удаления кэша, сохранение SHA-256 pin, отказ при
несовпадении pin/checksum и опасных tar entries (traversal, symlink, hardlink,
absolute path, duplicate path и oversized entry).

Реальный пакет установлен в отдельный APPLIANCE_CACHE_DIR. Новый проект
подключил SDK через .appliance/sdk и собрал ISO исключительно из кэшированной
платформы с готовыми kernel/BusyBox, без исходников Linux/BusyBox.

Doctor проверен в существующем demo/my-app: GRUB/xorriso, предоставляемые через
Nix, больше не вызывают ошибку. Mock-тесты stop проверили завершение по ACPI,
fallback после таймаута и немедленный --force с проверкой powered-off state.
Реальная пользовательская VM в этих проверках не выключалась.

Измеренный CLI: GNU release около 567 KiB; статический musl около 665 KiB.
Локальный backend.tar.gz — около 3.28 MiB. Это отдельно от host toolchain,
Nix cache, Cargo outputs и data disks. Публичный registry пока не настроен;
до первого релиза 0.1.0 используется локальный режим.
