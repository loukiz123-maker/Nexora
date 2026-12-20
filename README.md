# Nexora

Nexora — самостоятельный менеджер приложений для Arch Linux и CachyOS на Rust, eframe и egui.

## Запуск

```sh
./start.sh
```

Для локальной сборки и установки ярлыка в меню рабочего стола:

```sh
cargo build --release
./install-app.sh
```

Каталог приложений и настройки хранятся в `~/.config/nexora/apps.json`, приложения по умолчанию устанавливаются в `~/NexoraApps`. Для проверки обновлений требуется установленный Git и доступ к GitHub; для сборки приложений необходим Rust/Cargo.
