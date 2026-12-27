# Runtime SDK и data plane

```rust
use appliance_sdk::prelude::*;

let app = ApplianceSpec::new("example")
    .source_root(env!("CARGO_MANIFEST_DIR"))
    .persistent_directory("/opt/example/state")
    .service(ServiceSpec::once("prepare", "/usr/bin/prepare"))
    .service(ServiceSpec::restart("worker", "/usr/bin/worker")
        .after("prepare")
        .env("MESSAGE", "value with spaces")
        .working_directory("/srv")
        .ready_file("/run/worker.ready")
        .log_file("/var/log/worker.log")
        .restart_delay(2)
        .readiness_timeout(30)
        .user(65534, 65534));
```

`after` разрешает старт после успешного завершения once-службы или после старта
restart-службы. При заданном ready_file зависимая служба ждёт создания файла
самим приложением. PID 1 удаляет старый readiness-файл перед запуском. Циклы и
неизвестные зависимости отклоняются. Потеря готовности не останавливает уже
работающие зависимые службы. По истечении readiness_timeout PID 1 останавливает
неподготовленную службу; далее действует её restart policy. Ноль отключает
таймаут. user(uid, gid) задаёт числовую гостевую идентичность процесса.

stdout/stderr службы можно направить в log_file. Без log_file сохраняется
вывод в консоль. Ротация логов пока не реализована; автор должен учитывать
размер постоянного диска. Поля args старого services.conf пока не поддерживают
пробелы и shell quoting; env поддерживает произвольный UTF-8 без NUL.

Runtime control доступен через root-owned Unix socket:

```rust
let status = appliance_sdk::control::service_request("status", "worker")?;
appliance_sdk::control::service_request("restart", "worker")?;
```

Также control::network_config() читает типизированный сетевой конфиг,
control::apply_network(&config) сохраняет его и запрашивает restart сети.
При ошибке применения SDK сообщает, что конфиг уже сохранён.

Доступны status/start/stop/restart. Ответ accepted означает принятие запроса,
готовность проверяют последующим status или своим readiness-протоколом.
При stop/restart служба получает SIGTERM, после пяти секунд — SIGKILL.
Обычные BusyBox poweroff/reboot теперь запрашивают shutdown PID 1: завершение
служб, sync и системный вызов. Суффикс `-f` по-прежнему обходит этот путь.

persistent_directory сначала копирует исходное содержимое каталога образа
в отдельный каталог data disk, затем bind-монтирует его при загрузке. Следующие
образы сохраняют существующие данные; повторного применения начальных файлов
и автоматических миграций нет. Стандартные /var, /srv, /home и /root уже
постоянные при подключённом data disk.

## Zero-copy

`appliance_sdk::zerocopy::send_file_chunk` на Linux x86_64 использует sendfile:
данные файла не проходят через пользовательский payload buffer. API обновляет
явный offset, поддерживает короткие передачи и возвращает WouldBlock вызывающему
коду без скрытого buffered fallback. Это примитив для файловых потоков.

```rust
let sent = appliance_sdk::zerocopy::send_file_chunk(
    &file, &socket, &mut offset, 1024 * 1024,
)?;
```

Пример сравнения: `cargo run --release -p appliance-sdk --example zerocopy-bench`.
Он проверяет payload и показывает локальную скорость file-to-socket для buffered
I/O и sendfile. Это не измерение сетевой карты или NGFW throughput.

AF_XDP/UMEM, очереди пакетов, владение frame buffers и измерения NIC data plane
ещё не реализованы. zerocopy.config включает kernel prerequisites; реальная
поддержка режима требует проверки драйвера и успешного bind в zero-copy mode.
Нельзя определять её только по наличию BPF или виртуального NIC.

## Миграции приложения

```rust
.migration(MigrationSpec::new("state-v2", "/usr/bin/my-app")
    .arg("migrate-v2")
    .timeout(60))
```

Шаги выполняются в порядке объявления после подключения постоянного диска и
до запуска служб. Успех фиксируется fsync-маркером в /data/appliance-migrations;
повторная загрузка пропускает завершённый шаг. При ненулевом exit status или
таймауте службы приложения не запускаются, остаётся rescue-консоль, если она
включена в спецификации. Для миграций нужен подключённый data disk.

Миграция должна быть идемпотентной: после сбоя питания она может запуститься
повторно до записи маркера. Механизм не откатывает изменения данных автоматически.
Автор отвечает за резервную копию, совместимость схем и обратную миграцию.
Успешные шаги не следует менять задним числом; для новой схемы добавляют новый шаг.

Существующий data disk сохраняет network.conf, services.conf и service-options.conf.
Новые baked defaults не заменяют пользовательские настройки при пересборке ISO.
Их снимок доступен в /usr/lib/appliance/defaults; приложение может сравнить его
с текущими файлами и явно обновить конфиги из миграции. Запись в bind-монтированный
конфиг выполняют через существующий файл, а не rename поверх mount point.
