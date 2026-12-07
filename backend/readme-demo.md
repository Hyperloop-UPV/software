# Demo: la station completa

`crates/station/src/main.rs` lee los flags, el fichero de configuración y el
ADJ, y se lo pasa a `station::vehicle`, que lo arranca todo con
`vehicle.start()`:

1. `station::config` lee el JSON de `--config` (ver
   [`crates/station/src/config/README.md`](crates/station/src/config/README.md)).
   Es obligatorio, y también lo es `tcp.boards`: las placas a las que se
   conecta por TCP.
2. `core::git::update_adj` descarga la rama `--adj-branch` del ADJ
   (`adjv3-software` por defecto), y `core::adj::load_from_dir` lo carga. Con
   `--adj-dir` se carga una carpeta local sin descargar nada.
3. `station::vehicle` (ver
   [`crates/station/src/vehicle/README.md`](crates/station/src/vehicle/README.md))
   comprueba la configuración contra el ADJ y arranca:
   - `core::net::udp`, en `addresses["backend"]` y `ports["UDP"]` de
     `general_info.json`;
   - `core::net::tcp`, un cliente por placa de `tcp.boards`, contra el
     `ports["TCP_SERVER"]` de cada placa;
   - `station::event` (ver [`crates/station/src/event/README.md`](crates/station/src/event/README.md)),
     que aplica las reglas de errores y reparte lo que llega a
     `station::logging`, que graba en `<logging_path>/logger/<arranque>/` las
     sesiones que el front arranca y para, y a `station::pipeline`, que lo
     publica en el broker de `websocket`;
   - `station::http` en `http.address` (`127.0.0.1:4000` por defecto): los
     catálogos del ADJ (`/backend/adj/...`) y el WebSocket (`/backend/ws`);
   - el servidor SNTP, si `"sntp": true`, en `ports["SNTP"]` del ADJ o, si no
     lo tiene, en el 8123.

Desde `software/backend`, con Rust 1.98.0 y Cargo instalados (la primera
ejecución descarga las dependencias):

```sh
# Ejecutar.
cargo run -p station --release -- --config crates/station/config.json

# En local, contra un simulador de placas y testing-view en modo dev
# (es lo que hace pnpm dev).
cargo run -p station -- --config crates/station/config-dev.json

# Con un ADJ local, sin reenviar el fault de una placa al resto, y más detalle.
cargo run -p station --release -- --config crates/station/config.json \
    --adj-dir /ruta/al/adj --disable-propagate-fault --trace debug

# Todos los flags.
cargo run -p station -- --help

# Tests unitarios y doctests (incluye los de UDP, con socket real en loopback).
cargo test --workspace

# Prueba de carga de UDP (25 Mbit/s en paquetes de 76 bytes), ignorada por defecto.
cargo test -p software-core --features net --release manual_udp_load -- --ignored --nocapture

# Prueba de rendimiento de event (un millón de avisos), ignorada por defecto.
cargo test -p station --release manual_event -- --ignored --nocapture

# Generar documentación HTML de la API.
cargo doc --workspace --no-deps

# Comprobaciones de formato y lints.
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

Cómo se comporta:

- **Una configuración que no encaja con el ADJ no arranca nada**: una placa
  de `tcp.boards` que el ADJ no declara, un campo desconocido en el JSON o un
  puerto que falta en `general_info.json` paran el backend con código 1
  antes de abrir ningún socket.
- **Un error fatal lo para** y sale con código 1: un datagrama o una trama
  TCP que no se puede decodificar, perder el socket UDP, o quedarse sin
  ningún front más tiempo que `websocket.heartbeat_timeout_ms`. Antes de
  parar manda el fault a todas las placas TCP y el aviso al front.
- **Un fault que mande una placa** (paquete id 0, una protección de severidad
  `Fault` o un mensaje de nivel `Fault` o `Panic`) **no lo para**: se reenvía
  a todas las placas TCP, salvo con `--disable-propagate-fault`, y el front ve
  un aviso.
- **Ctrl+C** lo para limpio y sale con código 0: cierra los ficheros de la
  grabación en curso antes de salir.
- Para probarlo en local hace falta algo que haga de placas en las
  direcciones del ADJ (`127.0.0.9:50400` para UDP en `adjv3-software`), como
  `chimera-sender`, y un front, como testing-view.

Ojo: el ADJ va a la carpeta por defecto de `core::git`
(`~/.cache/hyperloop-control-station/adj` en Linux), la misma que usa el
backend de Go, y cada ejecución con conexión la sustituye por la rama de
`--adj-branch`. Sin conexión se usa lo que haya en esa carpeta, sea de la
rama que sea.

`crates/core/src/hello_world.rs` sigue en core como ejemplo de cómo se
escribe un módulo (docs, trazas, tests, doctest), pero `station` no lo usa.
