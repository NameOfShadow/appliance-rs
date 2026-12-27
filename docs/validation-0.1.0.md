# Подготовка appliance-rs 0.1.0: проверка

Дата: 27 декабря 2026. Это отчёт о локальной подготовке; он не означает,
что релиз опубликован или GitHub Actions уже выполнился.

## Подтверждено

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
  kernel Rust отключён. Это локальный GCC из Nix store; Ubuntu CI ещё не выполнялся.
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
  archive уже присутствовал локально. Полный release.sh из чистого Git checkout
  и GitHub Actions необходимо выполнить после push.
- Реальный VirtualBox недоступен: отсутствует /dev/vboxdrv. Его host CLI
  orchestration проверяется mock tests; целевой VM acceptance check описан
  в releasing.md и остаётся перед публикацией draft.
- QEMU TCG проверки функциональные; они не являются hardware/throughput benchmark.
- AF_XDP, guest A/B updates, rollback данных и готовый NGFW не входят в 0.1.0.
