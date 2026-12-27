# Подготовка appliance-rs 0.1.0: проверка

Дата: 27 декабря 2026. Отчёт включает локальные проверки и ручную приёмку
неопубликованного кандидата. Публикация релиза не подтверждена.

## GitHub CI и VirtualBox

- Commit `2904601` прошёл CI на Ubuntu и Release workflow для `v0.1.0`.
  Release run `52087770172` завершился успешно за 18 минут 16 секунд,
  включая сборку, QEMU-проверки, загрузку assets и создание draft.
- Комплект `appliance-rs-linux-x86_64.zip` скачан из Release run;
  SHA256SUMS проверил все файлы. Backend с SHA-256
  `a1a237a68a104a54fb713679542b278852c6e88a1c1156bbb25f50fed9ef891c`
  установлен в отдельный cache на хосте с Nix.
- Новый проект `v010-check-1798365034` собрал ISO с SDK из пакета и готовым
  minimal kernel. Настоящий VirtualBox загрузил VM, DHCP выдал IPv4.
- `stop --timeout 20` завершил VM через ACPI без forced power-off.
  Файл `/data/release-test.txt` сохранился после запуска и пересоздания VM;
  после `--recreate` изменился UUID, содержимое файла осталось `test`.
- Немедленный `stop && run --recreate` обнаружил временную блокировку VM
  при `unregistervm` (`VBOX_E_INVALID_OBJECT_STATE`). Повторное пересоздание
  после освобождения блокировки прошло успешно.
- Исправление в исходниках повторяет снятие регистрации до 10 секунд только
  для этой ошибки, проверяя состояние и путь конфигурации VM. Удаление файлов
  происходит только после успешного unregister. Mock-тест воспроизводит два
  отказа из-за блокировки перед успехом, а также проверяет сохранение файлов
  и data disk при другой ошибке. Прошли 19 Rust tests, пять Python tests,
  fmt, Clippy и проверки синтаксиса. Отдельная проверка публикации с mock `gh`
  покрывает новый релиз, публикацию draft, отказ менять public release,
  повреждённые assets и ошибку upload без последующей публикации.
- Исправление блокировки ещё должно попасть в пересобранный release candidate;
  немедленное пересоздание нужно повторить на новом скачанном пакете.

## Локальная подготовка до GitHub CI

- 19 Rust tests: cache integrity/portability, CLI/projects/VM orchestration,
  SDK/runtime formats, evdev event decoding и GitHub registry URL layout.
- Clippy с `--workspace --all-targets -- -D warnings`, Rust fmt.
- Четыре Python release tests: version/tag gate, подготовка cache-проекта с SHA pin,
  отказ при изменённых/повреждённых upstream sources;
  source archive сохраняет inputs/provenance/configs/notices, не включает
  guest disks и Cargo outputs, нормализует timestamp.
- Shell syntax и Python syntax; три workflow YAML разобраны локальным PyYAML.
- `tools/check-version.py --tag v0.1.0` принимает корректный tag;
  `--tag v0.1.1` отклоняет несовпадение.
- Статический Linux x86_64 musl CLI: версия 0.1.0, отсутствие ELF PT_INTERP.
- Реальный backend упакован и установлен в отдельный /tmp cache. Свежий проект
  собрал ISO с SDK из архива, без Linux/BusyBox sources; проверены SHA pin,
  перенос проекта и восстановление SDK при недоступном registry.
  Лог: `dist/validation/installed-backend-build.log`.
- Kernel firewall пересобран через LLVM с INPUT_EVDEV и без kernel Rust.
- Все четыре профиля затем полностью собраны через GCC 15.2.0: minimal
  2,696,192 байта; network 2,769,920; firewall 2,855,936; storage 3,515,392.
  Для каждого прошли resolved Kconfig и checksum checks, включён INPUT_EVDEV,
  kernel Rust отключён. Это локальный GCC из Nix store; результаты Ubuntu CI
  приведены отдельно выше.
- На QEMU TCG проведены три загрузки runtime-check: службы/env/cwd/UID/GID,
  DHCP/loopback, readiness/termination timeout, однократная миграция и persistence.
  Во второй загрузке QMP system_powerdown дал KEY_POWER; PID 1 завершил службы,
  выполнил sync/poweroff. В третьей загрузке записанный перед ACPI файл сохранился.
- После усиления shutdown повторный QEMU прогон подтвердил ожидание SIGKILL
  и reaping, успешный remount persistent storage read-only, чистую проверку
  `e2fsck -fn` и данные после следующей загрузки.
- Итоговый backend с четырьмя GCC profiles установлен в отдельный cache.
  Runtime-check собран через SDK из этого архива с обязательным SHA pin,
  при недоступном registry и без исходного backend checkout. Шесть QEMU boots:
  три firewall и по одной minimal/network/storage. Все прошли; каждый профиль
  подтвердил DHCP, сохранённый файл, однократную миграцию и ACPI shutdown.
  После ACPI для каждого профиля прошёл offline `e2fsck -fn`.
  Логи: `dist/validation/packaged-runtime-check.log` и `packaged-qemu-check.log`.
- Локальный тест первоначально обнаружил отсутствие backend-sha256 в копии
  runtime-check для CI. Подготовка вынесена в tools/prepare-runtime.py,
  SHA pin добавляется/обновляется явно; отдельный Python test проверяет это.
  Итоговый полный прогон после исправления прошёл.

## Границы проверки

- Fresh upstream downloads здесь невозможны: shell network недоступен.
  Проверка fetch/pack выполнена на небольших offline fixtures; настоящий Linux
  archive уже присутствовал локально. Fresh downloads и release.sh из чистого
  Git checkout затем прошли в GitHub Actions для commit `2904601`.
- Реальный VirtualBox недоступен: отсутствует /dev/vboxdrv. Его host CLI
  orchestration здесь проверяется mock tests. Результаты отдельной ручной
  проверки на настоящем VirtualBox приведены выше; исправленный кандидат
  требует повторной проверки перед публикацией.
- QEMU TCG проверки функциональные; они не являются hardware/throughput benchmark.
- AF_XDP, guest A/B updates, rollback данных и готовый NGFW не входят в 0.1.0.
