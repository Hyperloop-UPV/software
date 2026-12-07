# station

El backend de la Control Station de Hyperloop UPV: escucha a las placas del
pod, decodifica sus paquetes, los reenvía a los frontends y guarda un
registro en disco. Construido sobre [`software-core`](../core/README.md).

La librería ([`lib.rs`](src/lib.rs)) expone los módulos de station:

- [`vehicle`](src/vehicle/README.md): construye, arranca y para todos los
  módulos.
- [`config`](src/config/README.md): el fichero de configuración (JSON).
- [`event`](src/event/README.md): la comunicación entre los módulos.
- [`pipeline`](src/pipeline/README.md): convierte lo que reparte `event` en lo
  que muestra el front.
- [`payload`](src/payload/README.md): los mensajes que viajan por el
  WebSocket.
- [`websocket`](src/websocket/README.md): el broker y las conexiones con los
  frontends.
- [`http`](src/http/README.md): la API HTTP (catálogos del ADJ y el upgrade a
  WebSocket).

## Ejecutar

```sh
cargo run -p station --release -- --config crates/station/config.json
cargo run -p station -- --help
```

El binario ([`main.rs`](src/main.rs)) lee los flags, el fichero de
configuración y el ADJ (lo descarga de la rama `--adj-branch`, o lo carga de
`--adj-dir`) y se lo pasa a `vehicle`, que arranca todo con `vehicle.start()`.
Ver [`../../readme-demo.md`](../../readme-demo.md).
