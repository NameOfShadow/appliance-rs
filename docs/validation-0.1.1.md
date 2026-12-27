# Проверка appliance-rs 0.1.1

Дата: 27 декабря 2026. Локальная подготовка кандидата; публикация 0.1.1
и запуск обновлённого workflow на GitHub ещё не подтверждены.

## Выполнено

- Согласованы версии CLI, SDK, init, workspace Cargo.lock, SDK в example locks
  и platform в runtime-check. Проверка тега `v0.1.1` проходит.
- Прошли 22 Rust tests и 16 Python tests, fmt, Clippy и shell/Python syntax.
  Новые проверки покрывают получение backend из стандартного HTTPS registry,
  работу из кэша без сети и пересборку builder после переноса проекта.
- Собран статический Linux x86_64 musl CLI 0.1.1; ELF не содержит PT_INTERP.
- Из рабочих исходников экспортирован настоящий backend 0.1.1 с готовыми
  kernel profiles и BusyBox. Его локальный SHA-256:
  `545e32317adb0fee88e588a4553297664c0c058cfd8c88748e4f6e3c0aeffbb8`.
  Это тестовый пакет, не checksum будущего опубликованного релиза.
- Проверка standalone работает в отдельной временной папке и пустом кэше,
  без APPLIANCE_BACKEND и APPLIANCE_REGISTRY. HTTP transport имитирован `curl`,
  который выдаёт локальный пакет по ожидаемым публичным URL 0.1.1. Реальной
  загрузки из GitHub в этой проверке не было.
- CLI сам запросил backend.sha256 и backend.tar.gz, проверил пакет и создал
  новый проект с SHA pin и SDK из кэша. Upstream Linux/BusyBox source trees
  отсутствовали. Новый проект собрал ISO 14,129,152 байта.
- После переноса собранного проекта и удаления SDK link команда prepare
  восстановила SDK из кэша. Build с недоступным registry и CARGO_NET_OFFLINE
  пересобрал builder для нового пути и повторно создал ISO.
- Проверка переноса включена в release.sh для сборки из реального CI backend.
  Тесты выбора артефакта покрывают точный commit, происхождение CI run,
  ожидание CI, истечение retention и отказ обходить упавший CI. Публикация
  дополнительно сверяет commit и version в release.json.

## Оставшиеся проверки

- Полный GitHub CI: fresh upstream downloads, четыре kernel builds и QEMU.
- Загрузка опубликованных CLI/backend 0.1.1 из настоящего GitHub Releases:
  `./scripts/dev/check-standalone.sh 0.1.1` после публикации.
- Реальная проверка VirtualBox для предыдущего 0.1.0 описана в
  [validation-0.1.0.md](validation-0.1.0.md). Новая проверка не управляла
  пользовательскими VM и не изменяла их диски.

CLI/backend 0.1.1 публикуются вместе. Установленный CLI 0.1.1 обращается к
`releases/download/v0.1.1/`; до публикации этого backend новый пустой кэш
не сможет получить его с GitHub.
