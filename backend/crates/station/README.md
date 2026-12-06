# station

El backend de la Control Station de Hyperloop UPV: escucha a las placas del
pod, decodifica sus paquetes, los reenvía a los frontends y guarda un
registro en disco. Construido sobre [`software-core`](../core/README.md).

La librería ([`lib.rs`](src/lib.rs)) expone los módulos de station:

- [`event`](src/event/README.md): la comunicación entre los módulos.
- [`pipeline`](src/pipeline/README.md): convierte lo que reparte `event` en lo
  que muestra el front.
- [`payload`](src/payload/README.md): los mensajes que viajan por el
  WebSocket.
- [`websocket`](src/websocket/README.md): el broker y las conexiones con los
  frontends.
- [`http`](src/http/README.md): la API HTTP (catálogos del ADJ y el upgrade a
  WebSocket).

## Ejecutar la demo

```sh
cargo run -p station --release
```

El binario ([`main.rs`](src/main.rs)) descarga el ADJ, escucha en el puerto
UDP y pasa lo que llega por `event` a dos sustitutos de `logging` y
`pipeline`. Ver [`../../readme-demo.md`](../../readme-demo.md). El arranque
completo del backend (TCP, WebSocket y HTTP) y la carga de la configuración
quedan pendientes.
