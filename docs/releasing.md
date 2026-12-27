# GitHub и выпуск 0.2.0

Целевой репозиторий: `https://github.com/NameOfShadow/appliance-rs`.
Подготовка файлов не создаёт репозиторий на GitHub и не публикует релиз.

## Первая загрузка проекта

Создать пустой репозиторий `NameOfShadow/appliance-rs` на GitHub без автоматически
добавленных README/LICENSE. Из локальной рабочей копии с доступным `.git`:

```sh
git init -b main                 # только если Git ещё не инициализирован
git add .
git diff --cached --stat
git commit -m "Prepare appliance-rs 0.1.0"
git remote add origin https://github.com/NameOfShadow/appliance-rs.git
git push -u origin main
```

Если Git/remote уже существуют, использовать их, предварительно сверив
`git status` и `git remote -v`. Не перезаписывать существующую историю.
`.gitignore` исключает build/dist, Cargo outputs, `.appliance`, generated notices
и личный `demo/`. Публичные примеры находятся в `examples/`.

В Settings → Actions включить Actions. Workflow использует встроенный
`GITHUB_TOKEN`, отдельный PAT не требуется. Только job публикации релиза имеет
`contents: write`; сборки и PR используют `contents: read`.
В Settings → Code security включить private vulnerability reporting.
Для main рекомендуется запретить force-push и требовать успешный CI.

## Что делает CI

Push в main и pull request запускают `.github/workflows/ci.yml`, который вызывает
общий `build.yml`. Он работает на Ubuntu 24.04 x86_64:

1. Устанавливает host tools и Rust из `rust-toolchain.toml`.
2. Проверяет версии, fmt, unit/integration tests, Clippy и синтаксис скриптов.
3. Получает upstream sources из `config/sources.json` и сверяет SHA-256.
4. Собирает статический BusyBox через musl и четыре kernel profiles через GCC.
   Rust в ядре не нужен: PID 1 и SDK работают в userspace.
5. Собирает статический CLI, backend и соответствующие исходники с лицензиями.
6. Устанавливает именно полученный backend в отдельный временный кэш, создаёт
   свежий проект и собирает ISO без исходного backend checkout. Затем переносит
   собранный проект, удаляет SDK link и повторяет сборку с недоступным registry.
7. Через установленный архив собирает runtime-check и шесть раз запускает QEMU TCG:
   службы, сеть, таймауты, SIGKILL, миграции, persistence, ACPI shutdown и данные
   после следующего запуска. Firewall проходит три загрузки; остальные профили
   дополнительно загружаются с проверками DHCP, persistent data и ACPI. После
   ACPI ext4 переводится в read-only и проходит offline `e2fsck -fn`.
8. Загружает assets в artifact `appliance-rs-linux-x86_64` на семь дней.

Сборка использует JOBS=2 и ограничение памяти из kernel script; полный проход
может занять значительное время. CI не использует пользовательский data.vdi.
Старый локальный output `dist/releases/0.2.0` нужно переместить перед повторной
сборкой: скрипт отказывается перезаписывать результаты.
Сборка из Git требует чистый закоммиченный checkout, чтобы commit в release.json
точно соответствовал исходникам. Изменённые upstream source files в build/
также отклоняются; свои изменения ядра нужно отдельно включать в source recipes.

## Локальная полная сборка

На Ubuntu 24.04 нужны:

```sh
sudo apt-get update
sudo apt-get install -y build-essential musl-tools flex bison bc libelf-dev \
  libssl-dev python3 curl xz-utils bzip2 rsync grub-pc-bin grub-common xorriso \
  mtools cpio qemu-system-x86 e2fsprogs
rustup show active-toolchain
rustup component add rust-docs
APPLIANCE_KERNEL_LLVM=0 BUSYBOX_CROSS_COMPILE='' BUSYBOX_CC=musl-gcc \
  ./scripts/build/release.sh --tag v0.2.0
```

Для отдельной быстрой проверки: `./scripts/dev/check.sh`.
BusyBox получает Linux UAPI headers через `make headers_install` из закреплённого
kernel source tree в `build/linux-uapi/`. Для экспорта нужен `rsync`; путь
добавляется через `-idirafter`, без подключения host glibc headers к musl.
Nix/LLVM путь разработки сохраняется; release CI использует GCC, чтобы не
зависеть от Nix daemon или конкретной версии LLVM.

Сборка из `appliance-rs-sources.tar.gz` без Git:

```sh
tar -xzf appliance-rs-sources.tar.gz
cd appliance-rs-sources/appliance-rs
mkdir -p build
cp ../upstream/* build/
APPLIANCE_KERNEL_LLVM=0 BUSYBOX_CROSS_COMPILE='' BUSYBOX_CC=musl-gcc \
  ./scripts/build/release.sh --tag v0.2.0
```

Исходный commit и epoch берутся из SOURCE_COMMIT/SOURCE_DATE_EPOCH в source
archive. Generated configs находятся рядом в `generated-configs/`; recipes
в проекте пересоздают их. Build inputs/toolchain фиксируются, но одинаковые
бинарники между разными версиями host compiler не обещаются.

## Выпуск

Перед отправкой тега проверить кандидат из CI artifacts:

- Убедиться, что CI прошёл и SHA256SUMS проверяет все скачанные assets.
- Из скачанного CLI и backend создать, собрать и запустить отдельный проект
  в настоящем VirtualBox с новым именем VM и отдельным data disk.
- Записать файл в `/data`, выполнить `appliance stop --timeout 20`, убедиться,
  что forced power-off не применялся, и прочитать файл после повторного запуска.
- Проверить `appliance run --recreate`: данные должны сохраниться.
- Проверить, что source archive и notices доступны рядом с бинарниками.

После успешного CI и приёмки на нужном commit:

```sh
git tag -a v0.2.0 -m "appliance-rs 0.2.0"
git push origin v0.2.0
```

`release.yml` находит успешный push-run CI для **точного commit тега** в main
этого репозитория и использует его готовые assets. Если CI ещё работает,
workflow ждёт завершения вместо второй полной сборки. Артефакты PR, forks,
других workflow или другого commit не используются. Если артефакт истёк,
удалён или подходящего CI нет, выполняется одна полная release-сборка.
Упавший CI останавливает релиз; запуск с ошибкой не обходится повторной сборкой.
Затем проверяются SHA256SUMS, версия и commit в release.json, и workflow
**автоматически публикует GitHub Release**. Ручное нажатие Publish не требуется.
Если для тега уже есть
неопубликованный draft, workflow обновляет его assets и описание и публикует его.
Tag должен совпадать с версиями CLI/SDK/init/Cargo.lock. Workflow также можно
повторно запустить через Actions → Release → Run workflow, выбрав tag.
Описание берётся из `docs/release-VERSION.md`; подготовить этот файл до тега.
Опубликованные assets workflow не заменяет. Исправление опубликованной версии
выпускается новым номером; SHA pin существующих проектов сохраняется.

Можно отправить main и новый тег одним push. После обновления версий в Cargo
и подготовки описания новой версии:

```sh
version=$(python3 tools/check-version.py)
git tag -a "v$version" -m "appliance-rs $version"
git push --atomic origin main "v$version"
```

CI соберёт commit один раз; Release дождётся этого CI и опубликует его пакет.
При отдельном push тега после успешного CI релиз сразу переходит к скачиванию
готового пакета. Уже опубликованный `v0.1.0` не перемещать и не пересобирать;
для следующего релиза поднять версию. Срок хранения CI artifacts — семь дней.

После публикации стандартный CLI получает backend по адресу:
`https://github.com/NameOfShadow/appliance-rs/releases/download/v0.2.0/backend.tar.gz`.
До публикации установить backend из CI artifacts вручную. Артефакты Actions
остаются промежуточным хранилищем между build и publish; пользователям доступны
отдельные файлы в Releases. История предыдущей локальной проверки находится в
validation-2026-12-27.md; подготовка 0.1.0 — validation-0.1.0.md,
проверка 0.1.1 — validation-0.1.1.md. Для 0.2.0 см. release-0.2.0.md.

## Исправление неопубликованного кандидата

Если при ручной приёмке обнаружена ошибка, включить исправление в новый commit
и отправить main. Перед заменой тега убедиться на странице Releases, что
`v0.2.0` всё ещё **Draft** и никогда не публиковался. Опубликованную версию
не менять: для неё нужен следующий номер версии.

Из чистой рабочей копии с исправлением, уже отправленным в main:

```sh
previous_tag=$(git rev-parse refs/tags/v0.2.0)
git tag -fa v0.2.0 -m "appliance-rs 0.2.0"
git push --force-with-lease="refs/tags/v0.2.0:$previous_tag" origin refs/tags/v0.2.0
```

Lease предотвращает перезапись тега, если на сервере он уже изменился.
Сначала проверить исправленный кандидат из успешного CI run для нового commit.
После отправки тега Release workflow возьмёт проверенные пакеты CI, обновит assets и
описание draft и автоматически опубликует релиз. Не публиковать черновик вручную
во время сборки.
У старого тестового проекта SHA pin остаётся прежним: для проверки исправленного
backend создать новый проект с отдельным cache и VM.

## Assets

| Файл | Назначение |
| --- | --- |
| appliance-x86_64-linux-musl.tar.gz | CLI, лицензии и notices |
| appliance-x86_64-linux-musl | Отдельный статический CLI binary |
| backend.tar.gz / backend.sha256 | SDK, runtime recipes, готовые ядра и BusyBox |
| appliance-rs-sources.tar.gz | appliance-rs и upstream sources/configs для релиза |
| release.json | Commit, toolchain, upstream inputs, hashes и размеры assets |
| SHA256SUMS | Проверка целостности всех остальных assets |
| qemu-check.log | Лог функциональной проверки полученного backend |
| LICENSE / THIRD_PARTY.md | Условия распространения и состав |

GitHub source zip/tarball не содержит Linux/BusyBox: для их исходников нужен
именно `appliance-rs-sources.tar.gz`. Готовый универсальный ISO не публикуется;
авторы VA собирают собственные образы.

Справка GitHub: [permissions для workflow](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax),
[draft releases](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository),
[GitHub CLI release create](https://cli.github.com/manual/gh_release_create).
