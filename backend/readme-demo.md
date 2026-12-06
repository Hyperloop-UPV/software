# Demo: UDP → event → logging y pipeline

`crates/station/src/main.rs` junta, por ahora, las piezas que ya existen:

1. `core::git::update_adj` descarga el ADJ de la rama `adjv3-software`.
2. `core::adj::load_from_dir` lo carga.
3. Con él se construye el `core::protocol::Index`.
4. `core::net::udp::spawn_udp` abre el puerto UDP del ADJ:
   `addresses["backend"]` y `ports["UDP"]` de `general_info.json`.
5. `station::event` (ver [`crates/station/src/event/README.md`](crates/station/src/event/README.md))
   crea todas las colas, aplica las reglas de errores y reparte lo que llega
   a dos sustitutos: `logging` todavía no existe, y `station::pipeline` (ver
   [`crates/station/src/pipeline/README.md`](crates/station/src/pipeline/README.md))
   necesita el broker de `websocket`, que la demo no arranca. El de logging
   cuenta los paquetes por placa y escribe un resumen por segundo; el de
   pipeline cuenta la telemetría que le llega y escribe en el log lo que vería
   el front (conexiones, notices y órdenes).

Desde `software/backend`, con Rust 1.98.0 y Cargo instalados (la primera
ejecución descarga las dependencias):

```sh
# Ejecutar: una línea INFO por segundo con los paquetes recibidos por placa.
cargo run -p station --release

# Además, cada paquete con sus valores decodificados.
# (RUST_LOG=debug a secas también saca el detalle de gix durante la descarga.)
RUST_LOG=info,station=debug cargo run -p station --release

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

- **Un error fatal lo para** y sale con código 1: un datagrama que no se
  puede decodificar o perder el socket. El error lleva el nombre de la placa,
  sacado de la IP de quien lo mandó.
- **Un fault que mande una placa** (paquete id 0, que UDP reconoce sin mirar
  el ADJ) **no lo para**: se muestra el primero de cada placa. Reenviarlo al
  resto necesita TCP, que todavía no está, así que solo queda en la traza.
- **Ctrl+C** lo para limpio y sale con código 0.
- Para probarlo en local hace falta algo que mande paquetes a la dirección
  del ADJ (`127.0.0.9:50400` en `adjv3-software`), como un simulador de
  placas.

Ojo: el ADJ va a la carpeta por defecto de `core::git`
(`~/.cache/hyperloop-control-station/adj` en Linux), la misma que usa el
backend de Go, y cada ejecución con conexión la sustituye por
`adjv3-software`.

`crates/core/src/hello_world.rs` sigue en core como ejemplo de cómo se
escribe un módulo (docs, trazas, tests, doctest), pero `station` ya no lo
usa. Esta demo todavía no arranca TCP, websocket ni HTTP, ni carga TOML: los scripts
`pnpm dev` están preparados para la futura configuración del backend, que
esta demo no interpreta.
